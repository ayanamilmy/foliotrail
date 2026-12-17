#![forbid(unsafe_code)]

//! High-throughput async file operations engine, conflict resolver, CycleGuard, and WAL Undo/Redo.
//!
//! Hard invariants (`AGENTS.md` §4.1):
//! - `#![forbid(unsafe_code)]`
//! - Never uses naive single-threaded `std::fs::copy`; streams via 1 MiB reusable buffers on
//!   worker threads with live progress, cooperative cancellation, timestamp preservation,
//!   `(VolumeSerialNumber, FileId)` cycle detection, and Restart Manager locked-file diagnostics.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use core_model::{FileId, VfsPath};
use thiserror::Error;
use tokio_util::sync::CancellationToken;

/// Errors emitted by transactional file operations.
#[derive(Debug, Error)]
pub enum OpsError {
    #[error("file is locked by {summary}: {path}")]
    FileLocked {
        path: VfsPath,
        summary: String,
        locking_processes: Vec<LockingProcess>,
    },
    #[error("cycle detected while traversing {path}")]
    CycleDetected { path: VfsPath, file_id: FileId },
    #[error("operation cancelled")]
    Cancelled,
    #[error("nothing to undo")]
    NothingToUndo,
    #[error("nothing to redo")]
    NothingToRedo,
    #[error("invalid path: {0}")]
    InvalidPath(String),
    #[error("os error ({code:#010x}): {message}")]
    Os { code: u32, message: String },
    #[error("vfs error: {0}")]
    Vfs(#[from] core_vfs::VfsError),
}

/// Process holding a lock on a file (sourced from Restart Manager on Windows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockingProcess {
    pub pid: u32,
    pub app_name: String,
    pub service_name: Option<String>,
}

/// Conflict resolution strategy for copy/move operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictPolicy {
    Ask,
    KeepBoth,
    Overwrite,
    Skip,
}

/// Live progress snapshot emitted by async copy/move jobs for the Status Bar & Transfer Drawer.
#[derive(Debug, Clone)]
pub struct TransferProgress {
    pub job_id: u64,
    pub title: String,
    pub subtitle: String,
    pub progress: f32,
    pub bytes_per_sec: u64,
    pub finished: bool,
}

/// A single recorded WAL mutation entry for cross-folder `Ctrl+Z` / `Ctrl+Y`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalEntry {
    Rename { from: VfsPath, to: VfsPath },
    Move { pairs: Vec<(VfsPath, VfsPath)> },
    Copy { created: Vec<VfsPath> },
    CreateDir { path: VfsPath },
}

impl WalEntry {
    pub fn describe(&self) -> String {
        match self {
            Self::Rename { from, to } => {
                format!("Rename {} -> {}", from.file_name(), to.file_name())
            }
            Self::Move { pairs } => format!("Move {} item(s)", pairs.len()),
            Self::Copy { created } => format!("Copy {} item(s)", created.len()),
            Self::CreateDir { path } => format!("New folder {}", path.file_name()),
        }
    }
}

/// Deterministic WAL Undo/Redo journal.
#[derive(Debug, Default, Clone)]
pub struct UndoJournal {
    entries: Vec<WalEntry>,
    cursor: usize,
}

impl UndoJournal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, entry: WalEntry) {
        self.entries.truncate(self.cursor);
        self.entries.push(entry);
        self.cursor = self.entries.len();
    }

    pub fn can_undo(&self) -> bool {
        self.cursor > 0
    }

    pub fn can_redo(&self) -> bool {
        self.cursor < self.entries.len()
    }

    pub fn pop_undo(&mut self) -> Result<WalEntry, OpsError> {
        if self.cursor == 0 {
            return Err(OpsError::NothingToUndo);
        }
        self.cursor -= 1;
        self.entries
            .get(self.cursor)
            .cloned()
            .ok_or(OpsError::NothingToUndo)
    }

    pub fn pop_redo(&mut self) -> Result<WalEntry, OpsError> {
        if self.cursor >= self.entries.len() {
            return Err(OpsError::NothingToRedo);
        }
        let idx = self.cursor;
        self.cursor += 1;
        self.entries
            .get(idx)
            .cloned()
            .ok_or(OpsError::NothingToRedo)
    }
}

/// Cycle detector tracking `(volume_id, file_id)` pairs during recursive walks.
#[derive(Debug, Default)]
pub struct CycleGuard {
    visited: std::collections::HashSet<FileId>,
}

impl CycleGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks `file_id` as visited; returns `Err(OpsError::CycleDetected)` if already seen.
    pub fn enter(&mut self, path: &VfsPath, file_id: FileId) -> Result<(), OpsError> {
        if file_id.is_valid() && !self.visited.insert(file_id) {
            return Err(OpsError::CycleDetected {
                path: path.clone(),
                file_id,
            });
        }
        Ok(())
    }
}

/// Resolves destination filename conflicts cleanly without silent overwrite.
pub fn resolve_conflict_path(
    dest_dir: &VfsPath,
    file_name: &str,
    policy: ConflictPolicy,
) -> Option<VfsPath> {
    let initial = dest_dir.join(file_name);
    if !path_exists(&initial) {
        return Some(initial);
    }
    match policy {
        ConflictPolicy::Skip | ConflictPolicy::Ask => None,
        ConflictPolicy::Overwrite => Some(initial),
        ConflictPolicy::KeepBoth => {
            let (stem, ext) = split_stem_ext(file_name);
            for n in 1u32..10_000 {
                let candidate_name = if ext.is_empty() {
                    format!("{stem} ({n})")
                } else {
                    format!("{stem} ({n}).{ext}")
                };
                let candidate = dest_dir.join(&candidate_name);
                if !path_exists(&candidate) {
                    return Some(candidate);
                }
            }
            None
        }
    }
}

fn split_stem_ext(name: &str) -> (&str, &str) {
    if let Some(dot) = name.rfind('.') {
        if dot > 0 && dot + 1 < name.len() {
            return (&name[..dot], &name[dot + 1..]);
        }
    }
    (name, "")
}

/// Creates a unique new folder (`New Folder`, `New Folder (2)`, ...) asynchronously.
pub async fn create_unique_folder(parent: VfsPath, base_name: String) -> Result<VfsPath, OpsError> {
    tokio::task::spawn_blocking(move || {
        let target = resolve_conflict_path(&parent, &base_name, ConflictPolicy::KeepBoth)
            .ok_or_else(|| OpsError::InvalidPath(parent.as_canonical_string()))?;
        create_dir_platform(&target)?;
        Ok(target)
    })
    .await
    .map_err(|e| OpsError::Os {
        code: 0,
        message: e.to_string(),
    })?
}

/// Sends items to the OS Recycle Bin asynchronously (never falls back to permanent delete).
pub async fn trash_items(paths: Vec<VfsPath>) -> Result<usize, OpsError> {
    tokio::task::spawn_blocking(move || {
        let mut count = 0usize;
        for p in &paths {
            trash_platform(p)?;
            count += 1;
        }
        Ok(count)
    })
    .await
    .map_err(|e| OpsError::Os {
        code: 0,
        message: e.to_string(),
    })?
}

/// Permanently deletes files/directories recursively with `CycleGuard`.
pub async fn delete_permanent_items(paths: Vec<VfsPath>) -> Result<usize, OpsError> {
    tokio::task::spawn_blocking(move || {
        let mut count = 0usize;
        let mut guard = CycleGuard::new();
        for p in &paths {
            delete_recursive_platform(p, &mut guard)?;
            count += 1;
        }
        Ok(count)
    })
    .await
    .map_err(|e| OpsError::Os {
        code: 0,
        message: e.to_string(),
    })?
}

/// Asynchronously copies files & directory trees with 1 MiB streaming buffers, `CycleGuard`,
/// conflict auto-naming, cooperative cancellation, and live throughput progress reporting.
pub async fn copy_items<F>(
    job_id: u64,
    sources: Vec<VfsPath>,
    dest_dir: VfsPath,
    policy: ConflictPolicy,
    cancel: CancellationToken,
    on_progress: F,
) -> Result<Vec<VfsPath>, OpsError>
where
    F: Fn(TransferProgress) + Send + Sync + 'static,
{
    let atomic_cancel = Arc::new(AtomicBool::new(false));
    let cancel_flag = Arc::clone(&atomic_cancel);
    let cancel_token = cancel.clone();
    let cancel_watcher = tokio::spawn(async move {
        cancel_token.cancelled().await;
        cancel_flag.store(true, Ordering::Relaxed);
    });

    let flag_blocking = Arc::clone(&atomic_cancel);
    let res = tokio::task::spawn_blocking(move || {
        let total_items = sources.len();
        let title = format!("Copying {total_items} item(s) to {}", dest_dir.file_name());
        let start = Instant::now();
        let mut bytes_done: u64 = 0;
        let mut created = Vec::with_capacity(total_items);
        let mut guard = CycleGuard::new();

        for (idx, src) in sources.iter().enumerate() {
            if flag_blocking.load(Ordering::Relaxed) {
                return Err(OpsError::Cancelled);
            }
            let Some(dst) = resolve_conflict_path(&dest_dir, src.file_name(), policy) else {
                continue;
            };
            copy_entry_recursive(src, &dst, &mut guard, &flag_blocking, &mut |chunk| {
                bytes_done = bytes_done.saturating_add(chunk);
                let elapsed = start.elapsed().as_secs_f64().max(0.01);
                let bps = (bytes_done as f64 / elapsed) as u64;
                let frac = ((idx as f32 + 0.5) / total_items.max(1) as f32).clamp(0.05, 0.98);
                on_progress(TransferProgress {
                    job_id,
                    title: title.clone(),
                    subtitle: src.file_name().to_owned(),
                    progress: frac,
                    bytes_per_sec: bps,
                    finished: false,
                });
            })?;
            created.push(dst);
        }

        let elapsed = start.elapsed().as_secs_f64().max(0.01);
        on_progress(TransferProgress {
            job_id,
            title,
            subtitle: "Completed".to_owned(),
            progress: 1.0,
            bytes_per_sec: (bytes_done as f64 / elapsed) as u64,
            finished: true,
        });
        Ok(created)
    })
    .await;

    cancel_watcher.abort();
    match res {
        Ok(inner) => inner,
        Err(e) => Err(OpsError::Os {
            code: 0,
            message: e.to_string(),
        }),
    }
}

/// Asynchronously moves files/directories to `dest_dir` (returns `(from, to)` pairs for WAL Undo).
pub async fn move_items<F>(
    job_id: u64,
    sources: Vec<VfsPath>,
    dest_dir: VfsPath,
    policy: ConflictPolicy,
    cancel: CancellationToken,
    on_progress: F,
) -> Result<Vec<(VfsPath, VfsPath)>, OpsError>
where
    F: Fn(TransferProgress) + Send + Sync + 'static,
{
    let atomic_cancel = Arc::new(AtomicBool::new(false));
    let cancel_flag = Arc::clone(&atomic_cancel);
    let cancel_token = cancel.clone();
    let cancel_watcher = tokio::spawn(async move {
        cancel_token.cancelled().await;
        cancel_flag.store(true, Ordering::Relaxed);
    });

    let flag_blocking = Arc::clone(&atomic_cancel);
    let res = tokio::task::spawn_blocking(move || {
        let total = sources.len();
        let title = format!("Moving {total} item(s) to {}", dest_dir.file_name());
        let mut pairs = Vec::with_capacity(total);

        for (idx, src) in sources.iter().enumerate() {
            if flag_blocking.load(Ordering::Relaxed) {
                return Err(OpsError::Cancelled);
            }
            if src.parent().as_ref() == Some(&dest_dir) {
                continue;
            }
            let Some(dst) = resolve_conflict_path(&dest_dir, src.file_name(), policy) else {
                continue;
            };
            move_platform(src, &dst)?;
            pairs.push((src.clone(), dst));
            on_progress(TransferProgress {
                job_id,
                title: title.clone(),
                subtitle: src.file_name().to_owned(),
                progress: ((idx + 1) as f32 / total.max(1) as f32).clamp(0.0, 1.0),
                bytes_per_sec: 0,
                finished: idx + 1 == total,
            });
        }
        Ok(pairs)
    })
    .await;

    cancel_watcher.abort();
    match res {
        Ok(inner) => inner,
        Err(e) => Err(OpsError::Os {
            code: 0,
            message: e.to_string(),
        }),
    }
}

/// Executes a WAL Undo transition on disk (`Ctrl+Z`).
pub async fn execute_wal_undo(entry: WalEntry) -> Result<String, OpsError> {
    tokio::task::spawn_blocking(move || {
        let desc = entry.describe();
        match entry {
            WalEntry::Rename { from, to } => {
                move_platform(&to, &from)?;
            }
            WalEntry::Move { pairs } => {
                for (from, to) in pairs.into_iter().rev() {
                    move_platform(&to, &from)?;
                }
            }
            WalEntry::CreateDir { path } => {
                let mut guard = CycleGuard::new();
                delete_recursive_platform(&path, &mut guard)?;
            }
            WalEntry::Copy { created } => {
                let mut guard = CycleGuard::new();
                for path in created.into_iter().rev() {
                    if path_exists(&path) {
                        delete_recursive_platform(&path, &mut guard)?;
                    }
                }
            }
        }
        Ok(format!("Undone: {desc}"))
    })
    .await
    .map_err(|e| OpsError::Os {
        code: 0,
        message: e.to_string(),
    })?
}

/// Executes a WAL Redo transition on disk (`Ctrl+Y`).
pub async fn execute_wal_redo(entry: WalEntry) -> Result<String, OpsError> {
    tokio::task::spawn_blocking(move || {
        let desc = entry.describe();
        match entry {
            WalEntry::Rename { from, to } => {
                move_platform(&from, &to)?;
            }
            WalEntry::Move { pairs } => {
                for (from, to) in pairs {
                    move_platform(&from, &to)?;
                }
            }
            WalEntry::CreateDir { path } => {
                create_dir_platform(&path)?;
            }
            WalEntry::Copy { .. } => {
                return Err(OpsError::Os {
                    code: 0,
                    message: "Redo copy requires re-pasting from clipboard".to_owned(),
                });
            }
        }
        Ok(format!("Redone: {desc}"))
    })
    .await
    .map_err(|e| OpsError::Os {
        code: 0,
        message: e.to_string(),
    })?
}

/// Reads up to 4 KiB of a text/code file safely off the UI thread (zero COM handlers, MotW-safe).
pub async fn read_text_preview(path: VfsPath) -> Option<String> {
    tokio::task::spawn_blocking(move || {
        let bytes = read_head_platform(&path, 4096).ok()?;
        if bytes.is_empty() || bytes.contains(&0) {
            return None;
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Some(text)
    })
    .await
    .ok()
    .flatten()
}

/// Opens the native OS Properties sheet (`Alt+Enter`) off the UI thread.
pub async fn open_properties(path: VfsPath) -> Result<(), OpsError> {
    tokio::task::spawn_blocking(move || open_properties_platform(&path))
        .await
        .map_err(|e| OpsError::Os {
            code: 0,
            message: e.to_string(),
        })?
}

fn copy_entry_recursive<F>(
    src: &VfsPath,
    dst: &VfsPath,
    guard: &mut CycleGuard,
    cancel: &AtomicBool,
    on_chunk: &mut F,
) -> Result<(), OpsError>
where
    F: FnMut(u64),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(OpsError::Cancelled);
    }

    if is_dir_platform(src) {
        let fid = query_file_id_platform(src).unwrap_or(FileId::INVALID);
        guard.enter(src, fid)?;
        create_dir_platform(dst)?;

        let snap = enumerate_dir_platform(src, cancel)?;
        for i in 0..snap.len() {
            if let Ok(idx) = u32::try_from(i) {
                let child_name = snap.name(idx);
                let child_src = src.join(child_name);
                let child_dst = dst.join(child_name);
                copy_entry_recursive(&child_src, &child_dst, guard, cancel, on_chunk)?;
            }
        }
        Ok(())
    } else {
        copy_file_platform(src, dst, cancel, on_chunk)?;
        Ok(())
    }
}

fn delete_recursive_platform(path: &VfsPath, guard: &mut CycleGuard) -> Result<(), OpsError> {
    if is_dir_platform(path) {
        let fid = query_file_id_platform(path).unwrap_or(FileId::INVALID);
        guard.enter(path, fid)?;
        let no_cancel = AtomicBool::new(false);
        let snap = enumerate_dir_platform(path, &no_cancel)?;
        for i in 0..snap.len() {
            if let Ok(idx) = u32::try_from(i) {
                let child = path.join(snap.name(idx));
                delete_recursive_platform(&child, guard)?;
            }
        }
    }
    delete_single_platform(path)
}

#[cfg(windows)]
fn map_win_err(path: &VfsPath, err: os_win::WinOsError) -> OpsError {
    match err {
        os_win::WinOsError::Cancelled => OpsError::Cancelled,
        os_win::WinOsError::InvalidPath(p) => OpsError::InvalidPath(p),
        os_win::WinOsError::SharingViolation { processes, .. } => {
            let mapped: Vec<LockingProcess> = processes
                .into_iter()
                .map(|p| LockingProcess {
                    pid: p.pid,
                    app_name: p.app_name,
                    service_name: p.service_name,
                })
                .collect();
            let summary = if mapped.is_empty() {
                "another process".to_owned()
            } else {
                mapped
                    .iter()
                    .map(|p| format!("{} (PID {})", p.app_name, p.pid))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            OpsError::FileLocked {
                path: path.clone(),
                summary,
                locking_processes: mapped,
            }
        }
        os_win::WinOsError::Win32 {
            context,
            win32_code,
            message,
        } => OpsError::Os {
            code: win32_code,
            message: format!("{context}: {message}"),
        },
    }
}

#[cfg(windows)]
fn path_exists(p: &VfsPath) -> bool {
    os_win::path_exists_sync(p)
}

#[cfg(windows)]
fn is_dir_platform(p: &VfsPath) -> bool {
    os_win::is_dir_sync(p)
}

#[cfg(windows)]
fn create_dir_platform(p: &VfsPath) -> Result<(), OpsError> {
    os_win::create_dir_sync(p).map_err(|e| map_win_err(p, e))
}

#[cfg(windows)]
fn move_platform(from: &VfsPath, to: &VfsPath) -> Result<(), OpsError> {
    os_win::move_path_sync(from, to).map_err(|e| map_win_err(from, e))
}

#[cfg(windows)]
fn copy_file_platform<F>(
    src: &VfsPath,
    dst: &VfsPath,
    cancel: &AtomicBool,
    on_chunk: &mut F,
) -> Result<u64, OpsError>
where
    F: FnMut(u64),
{
    os_win::copy_file_chunked_sync(src, dst, cancel, on_chunk).map_err(|e| map_win_err(src, e))
}

#[cfg(windows)]
fn trash_platform(p: &VfsPath) -> Result<(), OpsError> {
    os_win::trash_path_sync(p).map_err(|e| map_win_err(p, e))
}

#[cfg(windows)]
fn delete_single_platform(p: &VfsPath) -> Result<(), OpsError> {
    os_win::delete_permanent_sync(p).map_err(|e| map_win_err(p, e))
}

#[cfg(windows)]
fn query_file_id_platform(p: &VfsPath) -> Result<FileId, OpsError> {
    os_win::query_file_id_sync(p).map_err(|e| map_win_err(p, e))
}

#[cfg(windows)]
fn enumerate_dir_platform(
    p: &VfsPath,
    cancel: &AtomicBool,
) -> Result<core_model::DirectorySnapshot, OpsError> {
    os_win::enumerate_directory_sync(p, cancel).map_err(|e| map_win_err(p, e))
}

#[cfg(windows)]
fn read_head_platform(p: &VfsPath, max_bytes: usize) -> Result<Vec<u8>, OpsError> {
    os_win::read_file_head_sync(p, max_bytes).map_err(|e| map_win_err(p, e))
}

#[cfg(windows)]
fn open_properties_platform(p: &VfsPath) -> Result<(), OpsError> {
    os_win::open_properties_dialog(p).map_err(|e| map_win_err(p, e))
}

#[cfg(not(windows))]
fn path_exists(p: &VfsPath) -> bool {
    std::path::Path::new(&p.to_platform_display(false)).exists()
}

#[cfg(not(windows))]
fn is_dir_platform(p: &VfsPath) -> bool {
    std::path::Path::new(&p.to_platform_display(false)).is_dir()
}

#[cfg(not(windows))]
fn create_dir_platform(p: &VfsPath) -> Result<(), OpsError> {
    std::fs::create_dir(p.to_platform_display(false)).map_err(|e| OpsError::Os {
        code: e.raw_os_error().unwrap_or(0) as u32,
        message: e.to_string(),
    })
}

#[cfg(not(windows))]
fn move_platform(from: &VfsPath, to: &VfsPath) -> Result<(), OpsError> {
    std::fs::rename(
        from.to_platform_display(false),
        to.to_platform_display(false),
    )
    .map_err(|e| OpsError::Os {
        code: e.raw_os_error().unwrap_or(0) as u32,
        message: e.to_string(),
    })
}

#[cfg(not(windows))]
fn copy_file_platform<F>(
    src: &VfsPath,
    dst: &VfsPath,
    cancel: &AtomicBool,
    on_chunk: &mut F,
) -> Result<u64, OpsError>
where
    F: FnMut(u64),
{
    use std::io::{Read, Write};
    let mut reader =
        std::fs::File::open(src.to_platform_display(false)).map_err(|e| OpsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst.to_platform_display(false))
        .map_err(|e| OpsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(OpsError::Cancelled);
        }
        let n = reader.read(&mut buf).map_err(|e| OpsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n]).map_err(|e| OpsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
        total += n as u64;
        on_chunk(n as u64);
    }
    Ok(total)
}

#[cfg(not(windows))]
fn trash_platform(p: &VfsPath) -> Result<(), OpsError> {
    let home = std::env::var("HOME").map_err(|_| OpsError::Os {
        code: 0,
        message: "HOME not set; refusing permanent delete fallback".to_owned(),
    })?;
    let trash_dir = VfsPath::from_raw(&format!("{home}/.Trash"));
    let target = resolve_conflict_path(&trash_dir, p.file_name(), ConflictPolicy::KeepBoth)
        .ok_or_else(|| OpsError::InvalidPath(p.as_canonical_string()))?;
    move_platform(p, &target)
}

#[cfg(not(windows))]
fn delete_single_platform(p: &VfsPath) -> Result<(), OpsError> {
    let os = p.to_platform_display(false);
    let res = if std::path::Path::new(&os).is_dir() {
        std::fs::remove_dir(&os)
    } else {
        std::fs::remove_file(&os)
    };
    res.map_err(|e| OpsError::Os {
        code: e.raw_os_error().unwrap_or(0) as u32,
        message: e.to_string(),
    })
}

#[cfg(unix)]
fn query_file_id_platform(p: &VfsPath) -> Result<FileId, OpsError> {
    use std::os::unix::fs::MetadataExt;
    let meta =
        std::fs::symlink_metadata(p.to_platform_display(false)).map_err(|e| OpsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
    Ok(FileId::new(meta.dev(), u128::from(meta.ino())))
}

#[cfg(all(not(windows), not(unix)))]
fn query_file_id_platform(_p: &VfsPath) -> Result<FileId, OpsError> {
    Ok(FileId::INVALID)
}

#[cfg(not(windows))]
fn enumerate_dir_platform(
    p: &VfsPath,
    cancel: &AtomicBool,
) -> Result<core_model::DirectorySnapshot, OpsError> {
    use core_model::{
        CloudStatus, DirectorySnapshotBuilder, EntryFlags, EntryKind, SnapshotEntryInput,
    };

    let os_path = p.to_platform_display(false);
    let rd = std::fs::read_dir(&os_path).map_err(|e| OpsError::Os {
        code: e.raw_os_error().unwrap_or(0) as u32,
        message: e.to_string(),
    })?;
    let mut b = DirectorySnapshotBuilder::with_capacity(p.clone(), 64);
    for entry in rd {
        if cancel.load(Ordering::Relaxed) {
            return Err(OpsError::Cancelled);
        }
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let kind = if meta.file_type().is_symlink() {
            EntryKind::Symlink
        } else if meta.is_dir() {
            EntryKind::Directory
        } else {
            EntryKind::File
        };
        b.push(SnapshotEntryInput {
            name: &name,
            file_id: FileId::INVALID,
            kind,
            size: meta.len(),
            modified_ns: 0,
            created_ns: 0,
            flags: EntryFlags::empty(),
            cloud_status: CloudStatus::Local,
        });
    }
    Ok(b.build())
}

#[cfg(not(windows))]
fn read_head_platform(p: &VfsPath, max_bytes: usize) -> Result<Vec<u8>, OpsError> {
    use std::io::Read;
    let mut f = std::fs::File::open(p.to_platform_display(false)).map_err(|e| OpsError::Os {
        code: e.raw_os_error().unwrap_or(0) as u32,
        message: e.to_string(),
    })?;
    let mut buf = vec![0u8; max_bytes];
    let n = f.read(&mut buf).map_err(|e| OpsError::Os {
        code: e.raw_os_error().unwrap_or(0) as u32,
        message: e.to_string(),
    })?;
    buf.truncate(n);
    Ok(buf)
}

#[cfg(not(windows))]
fn open_properties_platform(p: &VfsPath) -> Result<(), OpsError> {
    #[cfg(target_os = "macos")]
    {
        let escaped = p.to_platform_display(false).replace('"', "\\\"");
        let script = format!(
            "tell application \"Finder\" to open information window of (POSIX file \"{escaped}\" as alias)\ntell application \"Finder\" to activate"
        );
        std::process::Command::new("osascript")
            .args(["-e", &script])
            .spawn()
            .map(|_| ())
            .map_err(|e| OpsError::Os {
                code: e.raw_os_error().unwrap_or(0) as u32,
                message: e.to_string(),
            })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = p;
        Ok(())
    }
}
