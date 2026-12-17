#![forbid(unsafe_code)]

//! Overflow-resilient filesystem watcher and atomic-save coalescing engine (`AGENTS.md` §4.4).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use core_model::{VfsPath, VfsScheme};
use thiserror::Error;
use tokio::sync::mpsc;

/// Default debounce window for coalescing bursts and editor atomic-save sequences (50-100ms).
pub const DEFAULT_COALESCE_WINDOW: Duration = Duration::from_millis(75);

/// Watcher errors.
#[derive(Debug, Error)]
pub enum WatchError {
    #[error("failed to watch path {path}: {reason}")]
    WatchFailed { path: VfsPath, reason: String },
}

/// Raw change events emitted by OS watcher backends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawFsEvent {
    Created(VfsPath),
    Modified(VfsPath),
    Deleted(VfsPath),
    Renamed {
        from: VfsPath,
        to: VfsPath,
    },
    /// Emitted on `ERROR_NOTIFY_ENUM_DIR` or zero-byte overflow.
    Overflow(VfsPath),
}

/// Coalesced, UI-safe change summary after atomic-save collapsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoalescedEvent {
    FullDiffRefresh(VfsPath),
    ItemUpdated(VfsPath),
    ItemCreated(VfsPath),
    ItemDeleted(VfsPath),
    ItemRenamed { from: VfsPath, to: VfsPath },
}

/// Coalesces rapid bursts and editor atomic-save sequences (`write temp -> delete orig -> rename temp -> orig`)
/// within a configurable debounce window (default 75ms) so selection and inline rename stay intact.
#[derive(Debug)]
pub struct EventCoalescer {
    window: Duration,
    pending: Vec<(Instant, RawFsEvent)>,
}

impl EventCoalescer {
    pub fn new(window: Duration) -> Self {
        Self {
            window,
            pending: Vec::new(),
        }
    }

    pub fn window(&self) -> Duration {
        self.window
    }

    pub fn push(&mut self, event: RawFsEvent, now: Instant) {
        self.pending.push((now, event));
    }

    /// Flushes all pending events into coalesced actions.
    pub fn flush(&mut self) -> Vec<CoalescedEvent> {
        if self.pending.is_empty() {
            return Vec::new();
        }

        let events = std::mem::take(&mut self.pending);
        let mut overflow_dirs = Vec::new();
        let mut deleted_set: HashMap<VfsPath, usize> = HashMap::new();
        let mut created_set: HashMap<VfsPath, usize> = HashMap::new();
        let mut out: Vec<CoalescedEvent> = Vec::new();

        for (_, ev) in events {
            match ev {
                RawFsEvent::Overflow(dir) => {
                    if !overflow_dirs.contains(&dir) {
                        overflow_dirs.push(dir);
                    }
                }
                RawFsEvent::Created(path) => {
                    created_set.insert(path.clone(), out.len());
                    out.push(CoalescedEvent::ItemCreated(path));
                }
                RawFsEvent::Deleted(path) => {
                    deleted_set.insert(path.clone(), out.len());
                    out.push(CoalescedEvent::ItemDeleted(path));
                }
                RawFsEvent::Modified(path) => {
                    out.push(CoalescedEvent::ItemUpdated(path));
                }
                RawFsEvent::Renamed { from, to } => {
                    if let Some(del_idx) = deleted_set.remove(&to) {
                        if let Some(slot) = out.get_mut(del_idx) {
                            *slot = CoalescedEvent::ItemUpdated(to.clone());
                        }
                        if let Some(cr_idx) = created_set.remove(&from) {
                            if let Some(slot) = out.get_mut(cr_idx) {
                                *slot = CoalescedEvent::ItemUpdated(to.clone());
                            }
                        }
                    } else {
                        out.push(CoalescedEvent::ItemRenamed { from, to });
                    }
                }
            }
        }

        if !overflow_dirs.is_empty() {
            return overflow_dirs
                .into_iter()
                .map(CoalescedEvent::FullDiffRefresh)
                .collect();
        }

        let mut deduped = Vec::with_capacity(out.len());
        for ev in out {
            if deduped.last() != Some(&ev) {
                deduped.push(ev);
            }
        }
        deduped
    }
}

/// Active OS directory watcher piped through an async 75ms `EventCoalescer`.
///
/// Automatically stops the underlying OS watcher and debounce task on drop.
/// Skips network/UNC/virtual shares (never spins up sleeping NAS drives per AGENTS.md §4.4).
#[derive(Debug)]
pub struct ActiveDirWatch {
    #[cfg(windows)]
    _os_watcher: Option<os_win::WinDirWatcher>,
    #[cfg(not(windows))]
    _os_watcher: Option<notify::RecommendedWatcher>,
    debounce_task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for ActiveDirWatch {
    fn drop(&mut self) {
        if let Some(task) = self.debounce_task.take() {
            task.abort();
        }
    }
}

impl ActiveDirWatch {
    /// Starts watching a local directory on `runtime` and calls `on_batch` after each coalesced window.
    pub fn start<F>(
        dir: &VfsPath,
        window: Duration,
        runtime: &tokio::runtime::Handle,
        mut on_batch: F,
    ) -> Result<Self, WatchError>
    where
        F: FnMut(Vec<CoalescedEvent>) + Send + 'static,
    {
        // Per AGENTS.md §4.4: never attach active OS watchers to UNC/SMB/network/virtual roots.
        if dir.scheme() != VfsScheme::Local {
            return Ok(Self {
                _os_watcher: None,
                debounce_task: None,
            });
        }

        let (raw_tx, mut raw_rx) = mpsc::unbounded_channel::<RawFsEvent>();

        #[cfg(windows)]
        let os_watcher = {
            let tx_clone = raw_tx.clone();
            let w = os_win::start_directory_watcher(dir, move |ev| {
                let raw = match ev {
                    os_win::WinWatchEvent::Created(p) => RawFsEvent::Created(p),
                    os_win::WinWatchEvent::Modified(p) => RawFsEvent::Modified(p),
                    os_win::WinWatchEvent::Deleted(p) => RawFsEvent::Deleted(p),
                    os_win::WinWatchEvent::Renamed { from, to } => RawFsEvent::Renamed { from, to },
                    os_win::WinWatchEvent::Overflow(p) => RawFsEvent::Overflow(p),
                };
                let _ = tx_clone.send(raw);
            })
            .map_err(|err| WatchError::WatchFailed {
                path: dir.clone(),
                reason: err.to_string(),
            })?;
            Some(w)
        };
        #[cfg(not(windows))]
        let os_watcher = {
            use notify::Watcher;
            let root = dir.clone();
            let fail = |err: notify::Error| WatchError::WatchFailed {
                path: dir.clone(),
                reason: err.to_string(),
            };
            let mut watcher = notify::recommended_watcher(
                move |event: notify::Result<notify::Event>| match event {
                    Ok(ev) if matches!(ev.kind, notify::EventKind::Access(_)) => {}
                    Ok(ev) if !ev.need_rescan() && !ev.paths.is_empty() => {
                        for path in ev.paths {
                            let _ = raw_tx.send(RawFsEvent::Modified(VfsPath::from_raw(
                                &path.to_string_lossy(),
                            )));
                        }
                    }
                    _ => {
                        let _ = raw_tx.send(RawFsEvent::Overflow(root.clone()));
                    }
                },
            )
            .map_err(fail)?;
            watcher
                .watch(
                    std::path::Path::new(&dir.to_platform_display(false)),
                    notify::RecursiveMode::NonRecursive,
                )
                .map_err(fail)?;
            Some(watcher)
        };

        let debounce_task = runtime.spawn(async move {
            let mut coalescer = EventCoalescer::new(window);
            while let Some(first) = raw_rx.recv().await {
                coalescer.push(first, Instant::now());
                let deadline = tokio::time::Instant::now() + window;
                loop {
                    tokio::select! {
                        maybe_ev = raw_rx.recv() => {
                            match maybe_ev {
                                Some(ev) => coalescer.push(ev, Instant::now()),
                                None => break,
                            }
                        }
                        () = tokio::time::sleep_until(deadline) => break,
                    }
                }
                let batch = coalescer.flush();
                if !batch.is_empty() {
                    on_batch(batch);
                }
            }
        });

        Ok(Self {
            _os_watcher: os_watcher,
            debounce_task: Some(debounce_task),
        })
    }
}
