//! C-ABI FFI bridge connecting Phase 2 macOS (`app-mac` Swift + AppKit) to the exact same
//! OS-agnostic Rust engines (`core-model`, `core-state`, `core-vfs`, `core-ops`, `core-index`, `ui-tokens`).
//!
//! Safety invariants:
//! - Every `extern "C"` entrypoint validates pointers and wraps execution in `catch_unwind`
//!   so Rust panics can never unwind across the C-ABI boundary.
//! - All returned UTF-8 JSON strings are heap-allocated via `CString::into_raw` and MUST be
//!   freed via `ft_string_free`.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use core_index::{GitRepoStatus, SearchQuery};
use core_model::{CloudStatus, EntryKind, SortDirection, SortKey, VfsPath};
use core_ops::{ConflictPolicy, UndoJournal, WalEntry};
use core_state::{
    Action, AppState, Effect, FocusTarget, PaletteHit, PaneId, PaneViewModel, PreviewSnippet,
    SidebarEntry, SidebarIcon, SidebarSection, TabId, ToastLevel, TransferJobSummary, ViewMode,
    ViewModel,
};
use core_vfs::{LocalVfs, VfsBackend};
use serde::{Deserialize, Serialize};
use tokio::runtime::{Handle, Runtime};
use tokio_util::sync::CancellationToken;
use ui_tokens::{ChromeMetrics, Radii, Rgba, RowDensity, Spacing, ThemeMode, ThemeTokens};

/// Callback invoked from background worker threads when UI state changes.
pub type FtInvalidateCallback = Option<unsafe extern "C" fn(*mut c_void)>;

#[derive(Clone, Copy)]
struct CallbackSink {
    func: FtInvalidateCallback,
    user_data: usize,
}

impl CallbackSink {
    fn notify(self) {
        if let Some(f) = self.func {
            // SAFETY: Caller guarantees `user_data` remains valid until `ft_engine_free` completes.
            unsafe { f(self.user_data as *mut c_void) };
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct PinnedFolder {
    label: String,
    path: String,
}

struct EngineInner {
    state: AppState,
    in_flight: HashMap<(PaneId, TabId), CancellationToken>,
    folder_size_cancels: HashMap<(PaneId, TabId), CancellationToken>,
    git_cancels: HashMap<(PaneId, TabId), CancellationToken>,
    git_statuses: HashMap<(PaneId, TabId), (VfsPath, GitRepoStatus)>,
    search_cancel: Option<CancellationToken>,
    wal: UndoJournal,
    next_job_id: u64,
    last_preview_path: Option<VfsPath>,
    left_rows_rev: u64,
    right_rows_rev: u64,
    pinned_folders: Vec<PinnedFolder>,
}

impl EngineInner {
    fn bump_rows_rev(&mut self, pane: PaneId) {
        match pane {
            PaneId::Left => self.left_rows_rev = self.left_rows_rev.saturating_add(1),
            PaneId::Right => self.right_rows_rev = self.right_rows_rev.saturating_add(1),
        }
    }

    fn bump_all_rows_rev(&mut self) {
        self.left_rows_rev = self.left_rows_rev.saturating_add(1);
        self.right_rows_rev = self.right_rows_rev.saturating_add(1);
    }

    fn rows_rev(&self, pane: PaneId) -> u64 {
        match pane {
            PaneId::Left => self.left_rows_rev,
            PaneId::Right => self.right_rows_rev,
        }
    }
}

struct FtEngineCore {
    inner: Mutex<EngineInner>,
    handle: Handle,
    vfs: Arc<LocalVfs>,
    callback: CallbackSink,
}

/// Opaque C-ABI engine handle owned by the Swift AppKit shell.
pub struct FtEngine {
    core: Arc<FtEngineCore>,
    _runtime: Runtime,
}

impl std::fmt::Debug for FtEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FtEngine").finish_non_exhaustive()
    }
}

impl FtEngine {
    fn create(
        left_start: VfsPath,
        right_start: VfsPath,
        callback: CallbackSink,
    ) -> Result<Self, std::io::Error> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .thread_name("foliotrail-mac-io")
            .enable_all()
            .build()?;
        let handle = runtime.handle().clone();
        let (state, init_effects) = AppState::new(left_start, right_start, None);
        let pinned_folders = load_pinned_folders();
        let inner = Mutex::new(EngineInner {
            state,
            in_flight: HashMap::new(),
            folder_size_cancels: HashMap::new(),
            git_cancels: HashMap::new(),
            git_statuses: HashMap::new(),
            search_cancel: None,
            wal: UndoJournal::local(),
            next_job_id: 1,
            last_preview_path: None,
            left_rows_rev: 1,
            right_rows_rev: 1,
            pinned_folders,
        });
        let core = Arc::new(FtEngineCore {
            inner,
            handle,
            vfs: Arc::new(LocalVfs::new()),
            callback,
        });
        core.spawn_sidebar_discovery();
        core.execute_effects(init_effects);
        Ok(Self {
            core,
            _runtime: runtime,
        })
    }
}

impl FtEngineCore {
    fn spawn_sidebar_discovery(self: &Arc<Self>) {
        let core = Arc::clone(self);
        self.handle.spawn(async move {
            let custom_pins = core
                .inner
                .lock()
                .map(|g| g.pinned_folders.clone())
                .unwrap_or_default();

            let mut entries = Vec::new();
            let home_env = std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE"));
            if let Ok(home_str) = home_env {
                let home = VfsPath::from_raw(&home_str);
                entries.push(SidebarEntry {
                    section: SidebarSection::Pinned,
                    label: "Home".to_owned(),
                    path: home.clone(),
                    icon: SidebarIcon::Home,
                    online: true,
                    total_bytes: None,
                    free_bytes: None,
                });
                for (label, seg, icon) in [
                    ("Desktop", "Desktop", SidebarIcon::Desktop),
                    ("Documents", "Documents", SidebarIcon::Documents),
                    ("Downloads", "Downloads", SidebarIcon::Downloads),
                ] {
                    entries.push(SidebarEntry {
                        section: SidebarSection::Pinned,
                        label: label.to_owned(),
                        path: home.join(seg),
                        icon,
                        online: true,
                        total_bytes: None,
                        free_bytes: None,
                    });
                }

                #[cfg(target_os = "macos")]
                if std::path::Path::new("/Applications").exists() {
                    entries.push(SidebarEntry {
                        section: SidebarSection::Pinned,
                        label: "Applications".to_owned(),
                        path: VfsPath::from_raw("/Applications"),
                        icon: SidebarIcon::Folder,
                        online: true,
                        total_bytes: None,
                        free_bytes: None,
                    });
                }

                for pin in custom_pins {
                    let pin_path = VfsPath::from_raw(&pin.path);
                    let online =
                        std::path::Path::new(&pin_path.to_platform_display(false)).exists();
                    entries.push(SidebarEntry {
                        section: SidebarSection::Pinned,
                        label: pin.label,
                        path: pin_path,
                        icon: SidebarIcon::Folder,
                        online,
                        total_bytes: None,
                        free_bytes: None,
                    });
                }

                // Cloud & Trash shortcuts
                #[cfg(target_os = "macos")]
                {
                    let icloud = format!("{home_str}/Library/Mobile Documents/com~apple~CloudDocs");
                    if std::path::Path::new(&icloud).exists() {
                        entries.push(SidebarEntry {
                            section: SidebarSection::CloudAndNetwork,
                            label: "iCloud Drive".to_owned(),
                            path: VfsPath::from_raw(&icloud),
                            icon: SidebarIcon::Cloud,
                            online: true,
                            total_bytes: None,
                            free_bytes: None,
                        });
                    }
                    let trash = format!("{home_str}/.Trash");
                    if std::path::Path::new(&trash).exists() {
                        entries.push(SidebarEntry {
                            section: SidebarSection::CloudAndNetwork,
                            label: "Trash".to_owned(),
                            path: VfsPath::from_raw(&trash),
                            icon: SidebarIcon::RecycleBin,
                            online: true,
                            total_bytes: None,
                            free_bytes: None,
                        });
                    }
                }
            }

            let volumes = core.vfs.list_volumes().await;
            for v in volumes {
                entries.push(SidebarEntry {
                    section: SidebarSection::Drives,
                    label: v.label,
                    path: v.path,
                    icon: if v.is_removable {
                        SidebarIcon::RemovableDrive
                    } else {
                        SidebarIcon::Drive
                    },
                    online: true,
                    total_bytes: (v.total_bytes > 0).then_some(v.total_bytes),
                    free_bytes: (v.total_bytes > 0).then_some(v.free_bytes),
                });
            }

            entries.push(SidebarEntry {
                section: SidebarSection::CloudAndNetwork,
                label: "Volumes".to_owned(),
                path: VfsPath::volumes_root(),
                icon: SidebarIcon::Network,
                online: true,
                total_bytes: None,
                free_bytes: None,
            });

            if let Ok(mut guard) = core.inner.lock() {
                let _ = guard.state.dispatch(Action::SetSidebarEntries(entries));
            }
            core.callback.notify();
        });
    }

    fn dispatch(self: &Arc<Self>, action: Action) {
        let mutates_rows = action_mutates_rows(&action);
        let effects = {
            let Ok(mut guard) = self.inner.lock() else {
                return;
            };
            let eff = guard.state.dispatch(action);
            if let Some(target_pane) = mutates_rows {
                match target_pane {
                    Some(p) => guard.bump_rows_rev(p),
                    None => guard.bump_all_rows_rev(),
                }
            }
            eff
        };
        self.execute_effects(effects);
        self.sync_preview();
    }

    fn refresh_open_panes(self: &Arc<Self>) {
        let dual = self
            .inner
            .lock()
            .map(|g| g.state.dual_pane)
            .unwrap_or(false);
        self.dispatch(Action::Refresh(PaneId::Left));
        if dual {
            self.dispatch(Action::Refresh(PaneId::Right));
        }
    }

    fn show_toast(self: &Arc<Self>, level: ToastLevel, text: String) {
        if let Ok(mut g) = self.inner.lock() {
            let _ = g.state.dispatch(Action::ShowToast { level, text });
        }
        self.callback.notify();
    }

    fn sync_preview(self: &Arc<Self>) {
        let target = {
            let Ok(mut guard) = self.inner.lock() else {
                return;
            };
            if !guard.state.preview_pane_open {
                guard.last_preview_path = None;
                return;
            }
            let focused = guard.state.focused_regular_file(guard.state.active_pane);
            if focused == guard.last_preview_path {
                return;
            }
            guard.last_preview_path = focused.clone();
            if focused.is_none() {
                guard.state.preview_snippet = None;
                return;
            }
            focused
        };
        let Some(path) = target else {
            return;
        };
        let core = Arc::clone(self);
        self.handle.spawn(async move {
            let snippet =
                core_ops::read_text_preview(path.clone())
                    .await
                    .map(|text| PreviewSnippet {
                        path,
                        text,
                        image: None,
                    });
            if let Ok(mut guard) = core.inner.lock() {
                let _ = guard.state.dispatch(Action::SetPreviewSnippet(snippet));
            }
            core.callback.notify();
        });
    }

    fn execute_effects(self: &Arc<Self>, effects: Vec<Effect>) {
        let mut should_notify = false;

        for effect in effects {
            match effect {
                Effect::LoadDirectory {
                    pane,
                    tab_id,
                    token,
                    path,
                } => {
                    let (cancel, sz_cancel, git_cancel) = {
                        let Ok(mut guard) = self.inner.lock() else {
                            continue;
                        };
                        if let Some(prev) = guard.in_flight.remove(&(pane, tab_id)) {
                            prev.cancel();
                        }
                        if let Some(prev_sz) = guard.folder_size_cancels.remove(&(pane, tab_id)) {
                            prev_sz.cancel();
                        }
                        if let Some(prev_git) = guard.git_cancels.remove(&(pane, tab_id)) {
                            prev_git.cancel();
                        }
                        let c = CancellationToken::new();
                        let s = CancellationToken::new();
                        let g = CancellationToken::new();
                        guard.in_flight.insert((pane, tab_id), c.clone());
                        guard.folder_size_cancels.insert((pane, tab_id), s.clone());
                        guard.git_cancels.insert((pane, tab_id), g.clone());
                        (c, s, g)
                    };

                    // Kick off async Git inspection concurrently (never delays directory listing!)
                    if !path.is_virtual() && !path.is_archive() {
                        let core_git = Arc::clone(self);
                        let git_dir = path.clone();
                        self.handle.spawn(async move {
                            let status =
                                core_index::inspect_git_repo_async(git_dir.clone(), git_cancel)
                                    .await;
                            if let Ok(mut g) = core_git.inner.lock() {
                                let still_same = g
                                    .state
                                    .pane(pane)
                                    .tabs
                                    .iter()
                                    .find(|t| t.id == tab_id)
                                    .is_some_and(|t| t.path == git_dir);
                                if still_same {
                                    let changed = match status {
                                        Some(st) => {
                                            let prev = g
                                                .git_statuses
                                                .insert((pane, tab_id), (git_dir, st));
                                            prev.is_none() || true
                                        }
                                        None => g.git_statuses.remove(&(pane, tab_id)).is_some(),
                                    };
                                    if changed {
                                        g.bump_rows_rev(pane);
                                    }
                                }
                            }
                            core_git.callback.notify();
                        });
                    } else if let Ok(mut g) = self.inner.lock() {
                        g.git_statuses.remove(&(pane, tab_id));
                    }

                    let core = Arc::clone(self);
                    self.handle.spawn(async move {
                        let res = core.vfs.list_dir(&path, cancel).await;
                        let space = if res.is_ok() && !path.is_virtual() && !path.is_archive() {
                            core.vfs.query_volume_space(&path).await
                        } else {
                            None
                        };
                        let action = match res {
                            Ok(snapshot) => {
                                let snap_arc = Arc::new(snapshot);
                                if !path.is_virtual() && !path.is_archive() {
                                    let mut folders = Vec::new();
                                    for i in 0..snap_arc.len() {
                                        if let Ok(idx) = u32::try_from(i) {
                                            if snap_arc.kind(idx) == EntryKind::Directory {
                                                folders.push(snap_arc.name(idx).to_owned());
                                                if folders.len() >= 48 {
                                                    break;
                                                }
                                            }
                                        }
                                    }
                                    if !folders.is_empty() {
                                        let dir_for_sz = path.clone();
                                        let core_sz = Arc::clone(&core);
                                        tokio::spawn(async move {
                                            core_index::aggregate_folder_sizes_async(
                                                dir_for_sz.clone(),
                                                folders,
                                                sz_cancel,
                                                move |folder_name, size_bytes| {
                                                    if let Ok(mut g) = core_sz.inner.lock() {
                                                        let _ = g.state.dispatch(
                                                            Action::FolderSizeComputed {
                                                                pane,
                                                                tab_id,
                                                                dir_path: dir_for_sz.clone(),
                                                                folder_name,
                                                                size_bytes,
                                                            },
                                                        );
                                                        g.bump_rows_rev(pane);
                                                    }
                                                    core_sz.callback.notify();
                                                },
                                            )
                                            .await;
                                        });
                                    }
                                }
                                Action::SnapshotLoaded {
                                    pane,
                                    tab_id,
                                    token,
                                    snapshot: snap_arc,
                                    volume_free_bytes: space.map(|(f, _)| f),
                                    volume_total_bytes: space.map(|(_, t)| t),
                                }
                            }
                            Err(core_vfs::VfsError::Cancelled) => return,
                            Err(err) => Action::SnapshotFailed {
                                pane,
                                tab_id,
                                token,
                                error: err.to_string(),
                            },
                        };

                        if let Ok(mut guard) = core.inner.lock() {
                            let _ = guard.state.dispatch(action);
                            guard.bump_rows_rev(pane);
                        }
                        core.sync_preview();
                        core.callback.notify();
                    });
                }
                Effect::CancelLoad { pane, tab_id } => {
                    if let Ok(mut guard) = self.inner.lock() {
                        if let Some(prev) = guard.in_flight.remove(&(pane, tab_id)) {
                            prev.cancel();
                        }
                        if let Some(prev_sz) = guard.folder_size_cancels.remove(&(pane, tab_id)) {
                            prev_sz.cancel();
                        }
                        if let Some(prev_git) = guard.git_cancels.remove(&(pane, tab_id)) {
                            prev_git.cancel();
                        }
                    }
                }
                Effect::OpenFile { path } => {
                    let core = Arc::clone(self);
                    self.handle.spawn(async move {
                        if !path.is_archive() {
                            if let Err(err) = core.vfs.open_default(&path).await {
                                core.show_toast(ToastLevel::Warning, format!("Open failed: {err}"));
                            }
                        }
                    });
                }
                Effect::LaunchTerminal { shell, cwd } => {
                    let vfs = Arc::clone(&self.vfs);
                    let effective = if cwd.is_archive() {
                        cwd.archive_host_path()
                            .and_then(|h| h.parent())
                            .unwrap_or(cwd)
                    } else {
                        cwd
                    };
                    self.handle.spawn(async move {
                        let _ = vfs.launch_terminal(&shell, &effective).await;
                    });
                }
                Effect::RequestRename {
                    pane: _,
                    from,
                    new_name,
                } => {
                    let core = Arc::clone(self);
                    self.handle.spawn(async move {
                        match core.vfs.rename(&from, &new_name).await {
                            Ok(to) => {
                                if let Ok(mut g) = core.inner.lock() {
                                    g.wal.record(WalEntry::Rename {
                                        from: from.clone(),
                                        to: to.clone(),
                                    });
                                }
                                core.show_toast(
                                    ToastLevel::Success,
                                    format!("Renamed to {}", to.file_name()),
                                );
                                core.refresh_open_panes();
                            }
                            Err(err) => {
                                core.show_toast(
                                    ToastLevel::Warning,
                                    format!("Rename failed: {err}"),
                                );
                            }
                        }
                    });
                }
                Effect::CopyItems { sources, dest_dir } => {
                    self.spawn_copy_job(sources, dest_dir);
                }
                Effect::MoveItems { sources, dest_dir } => {
                    self.spawn_move_job(sources, dest_dir);
                }
                Effect::TrashItems { paths, .. } => {
                    let core = Arc::clone(self);
                    self.handle.spawn(async move {
                        match core_ops::trash_items(paths).await {
                            Ok(n) => {
                                core.show_toast(
                                    ToastLevel::Success,
                                    format!("Moved {n} item(s) to Trash"),
                                );
                                core.refresh_open_panes();
                            }
                            Err(err) => {
                                core.show_toast(
                                    ToastLevel::Warning,
                                    format!("Trash failed: {err}"),
                                );
                            }
                        }
                    });
                }
                Effect::PermanentDeleteItems { paths, .. } => {
                    let core = Arc::clone(self);
                    self.handle.spawn(async move {
                        match core_ops::delete_permanent_items(paths).await {
                            Ok(n) => {
                                core.show_toast(
                                    ToastLevel::Warning,
                                    format!("Permanently deleted {n} item(s)"),
                                );
                                core.refresh_open_panes();
                            }
                            Err(err) => {
                                core.show_toast(ToastLevel::Error, format!("Delete failed: {err}"));
                            }
                        }
                    });
                }
                Effect::CreateNewFolder { parent, .. } => {
                    let core = Arc::clone(self);
                    self.handle.spawn(async move {
                        match core_ops::create_unique_folder(parent, "New Folder".to_owned()).await
                        {
                            Ok(created) => {
                                let name = created.file_name().to_owned();
                                if let Ok(mut g) = core.inner.lock() {
                                    g.wal.record(WalEntry::CreateDir { path: created });
                                }
                                core.show_toast(
                                    ToastLevel::Success,
                                    format!("Created folder \"{name}\""),
                                );
                                core.refresh_open_panes();
                            }
                            Err(err) => {
                                core.show_toast(
                                    ToastLevel::Error,
                                    format!("New folder failed: {err}"),
                                );
                            }
                        }
                    });
                }
                Effect::UndoLastOp => {
                    let core = Arc::clone(self);
                    self.handle.spawn(async move {
                        let popped = core
                            .inner
                            .lock()
                            .ok()
                            .and_then(|mut g| g.wal.pop_undo().ok());
                        match popped {
                            Some(entry) => match core_ops::execute_wal_undo(entry).await {
                                Ok(msg) => {
                                    core.show_toast(ToastLevel::Success, msg);
                                    core.refresh_open_panes();
                                }
                                Err(err) => {
                                    core.show_toast(
                                        ToastLevel::Warning,
                                        format!("Undo failed: {err}"),
                                    );
                                }
                            },
                            None => core.show_toast(ToastLevel::Info, "Nothing to undo".to_owned()),
                        }
                    });
                }
                Effect::RedoLastOp => {
                    let core = Arc::clone(self);
                    self.handle.spawn(async move {
                        let popped = core
                            .inner
                            .lock()
                            .ok()
                            .and_then(|mut g| g.wal.pop_redo().ok());
                        match popped {
                            Some(entry) => match core_ops::execute_wal_redo(entry).await {
                                Ok(msg) => {
                                    core.show_toast(ToastLevel::Success, msg);
                                    core.refresh_open_panes();
                                }
                                Err(err) => {
                                    core.show_toast(
                                        ToastLevel::Warning,
                                        format!("Redo failed: {err}"),
                                    );
                                }
                            },
                            None => core.show_toast(ToastLevel::Info, "Nothing to redo".to_owned()),
                        }
                    });
                }
                Effect::OpenProperties { path } => {
                    self.handle.spawn(async move {
                        let _ = core_ops::open_properties(path).await;
                    });
                }
                Effect::RunShellVerb { .. } => self.show_toast(
                    ToastLevel::Warning,
                    "Windows shell commands unavailable".into(),
                ),
                Effect::LoadPreviewText { path } => {
                    let core = Arc::clone(self);
                    self.handle.spawn(async move {
                        let snippet = core_ops::read_text_preview(path.clone()).await.map(|text| {
                            PreviewSnippet {
                                path,
                                text,
                                image: None,
                            }
                        });
                        if let Ok(mut g) = core.inner.lock() {
                            let _ = g.state.dispatch(Action::SetPreviewSnippet(snippet));
                        }
                        core.callback.notify();
                    });
                }
                Effect::RunGlobalSearch { token, root, query } => {
                    let cancel = {
                        let Ok(mut g) = self.inner.lock() else {
                            continue;
                        };
                        if let Some(prev) = g.search_cancel.take() {
                            prev.cancel();
                        }
                        let c = CancellationToken::new();
                        g.search_cancel = Some(c.clone());
                        c
                    };
                    let core = Arc::clone(self);
                    self.handle.spawn(async move {
                        let q = SearchQuery {
                            root,
                            pattern: query,
                            limit: 32,
                        };
                        if let Ok(resp) = core_index::search_async(q, cancel).await {
                            let results = resp
                                .hits
                                .into_iter()
                                .map(|h| PaletteHit {
                                    path: h.path,
                                    is_dir: h.is_dir,
                                    size: h.size,
                                })
                                .collect();
                            if let Ok(mut g) = core.inner.lock() {
                                let _ = g.state.dispatch(Action::SetPaletteResults {
                                    token,
                                    backend_label: resp.backend.label().to_owned(),
                                    results,
                                });
                            }
                            core.callback.notify();
                        }
                    });
                }
                Effect::CopyPathToClipboard { .. }
                | Effect::StartOleDrag { .. }
                | Effect::SyncNativeTheme(_)
                | Effect::InvalidateUi => {
                    should_notify = true;
                }
                // File History currently renders in the native Windows shell. The macOS bridge
                // shares the reducer but has no history sheet controls yet, so these effects
                // have no host target here; keep them inert rather than blocking the shared API.
                Effect::HistoryLoadOverview
                | Effect::HistoryGitProbe
                | Effect::HistoryGitStageAll
                | Effect::HistoryGitUnstageAll
                | Effect::HistoryLoadPreview { .. }
                | Effect::HistoryLoadCompare { .. }
                | Effect::HistoryPlanRestore { .. }
                | Effect::HistoryPlanRestorePath { .. }
                | Effect::HistoryRestore { .. }
                | Effect::HistorySaveAs { .. }
                | Effect::HistoryTogglePin { .. }
                | Effect::HistoryCreateRestorePoint
                | Effect::HistoryPlanMerge { .. }
                | Effect::HistoryMerge { .. }
                | Effect::HistoryPlanGc { .. }
                | Effect::HistoryGc { .. }
                | Effect::HistoryRetryRecovery
                | Effect::HistoryAcceptRecovery
                | Effect::HistoryExportRecovery
                // Windows-only compare/merge and dialog-assistant sheets are inert on macOS;
                // the shared reducers and their tests still compile and run here.
                | Effect::Compare(_)
                | Effect::Assistant(_) => {}
            }
        }

        if should_notify {
            self.callback.notify();
        }
    }

    fn spawn_copy_job(self: &Arc<Self>, sources: Vec<VfsPath>, dest_dir: VfsPath) {
        if sources.is_empty() || dest_dir.is_virtual() || dest_dir.is_archive() {
            return;
        }
        let job_id = self.alloc_job_id();
        let core = Arc::clone(self);
        let core_prog = Arc::clone(self);
        self.handle.spawn(async move {
            let journal = core
                .inner
                .lock()
                .map(|g| g.wal.clone())
                .map_err(|_| core_ops::OpsError::Unsafe("journal locked".into()));
            let res = match journal {
                Err(e) => Err(e),
                Ok(j) => {
                    j.transfer(
                        job_id,
                        sources,
                        dest_dir,
                        core_ops::TransferMode::Copy(ConflictPolicy::KeepBoth),
                        CancellationToken::new(),
                        move |prog| {
                            if let Ok(mut g) = core_prog.inner.lock() {
                                let _ = g.state.dispatch(Action::UpsertTransferJob(
                                    TransferJobSummary {
                                        id: prog.job_id,
                                        title: prog.title,
                                        subtitle: prog.subtitle,
                                        progress: prog.progress,
                                        bytes_per_sec: prog.bytes_per_sec,
                                        paused: false,
                                    },
                                ));
                            }
                            core_prog.callback.notify();
                        },
                    )
                    .await
                }
            };
            if let Ok(mut g) = core.inner.lock() {
                let _ = g.state.dispatch(Action::RemoveTransferJob(job_id));
                match res {
                    Ok(n) => {
                        let _ = g.state.dispatch(Action::ShowToast {
                            level: ToastLevel::Success,
                            text: format!("Copied {n} item(s) — ⌘Z to undo"),
                        });
                    }
                    Err(err) => {
                        let _ = g.state.dispatch(Action::ShowToast {
                            level: ToastLevel::Error,
                            text: format!("Copy failed: {err}"),
                        });
                    }
                }
            }
            core.refresh_open_panes();
        });
    }

    fn spawn_move_job(self: &Arc<Self>, sources: Vec<VfsPath>, dest_dir: VfsPath) {
        if sources.is_empty() || dest_dir.is_virtual() || dest_dir.is_archive() {
            return;
        }
        let job_id = self.alloc_job_id();
        let core = Arc::clone(self);
        let core_prog = Arc::clone(self);
        self.handle.spawn(async move {
            let journal = core
                .inner
                .lock()
                .map(|g| g.wal.clone())
                .map_err(|_| core_ops::OpsError::Unsafe("journal locked".into()));
            let res = match journal {
                Err(e) => Err(e),
                Ok(j) => {
                    j.transfer(
                        job_id,
                        sources,
                        dest_dir,
                        core_ops::TransferMode::Move(ConflictPolicy::KeepBoth),
                        CancellationToken::new(),
                        move |prog| {
                            if let Ok(mut g) = core_prog.inner.lock() {
                                let _ = g.state.dispatch(Action::UpsertTransferJob(
                                    TransferJobSummary {
                                        id: prog.job_id,
                                        title: prog.title,
                                        subtitle: prog.subtitle,
                                        progress: prog.progress,
                                        bytes_per_sec: prog.bytes_per_sec,
                                        paused: false,
                                    },
                                ));
                            }
                            core_prog.callback.notify();
                        },
                    )
                    .await
                }
            };
            if let Ok(mut g) = core.inner.lock() {
                let _ = g.state.dispatch(Action::RemoveTransferJob(job_id));
                match res {
                    Ok(n) => {
                        let _ = g.state.dispatch(Action::ShowToast {
                            level: ToastLevel::Success,
                            text: format!("Moved {n} item(s) — ⌘Z to undo"),
                        });
                    }
                    Err(err) => {
                        let _ = g.state.dispatch(Action::ShowToast {
                            level: ToastLevel::Warning,
                            text: format!("Move failed: {err}"),
                        });
                    }
                }
            }
            core.refresh_open_panes();
        });
    }

    fn spawn_batch_rename(self: &Arc<Self>, pairs: Vec<(VfsPath, VfsPath)>) {
        let core = Arc::clone(self);
        self.handle.spawn(async move {
            match core_ops::batch_rename_items(pairs).await {
                Ok(committed) => {
                    let n = committed.len();
                    if n > 0 {
                        if let Ok(mut g) = core.inner.lock() {
                            g.wal.record(WalEntry::BatchRename { pairs: committed });
                        }
                        core.show_toast(
                            ToastLevel::Success,
                            format!("Batch renamed {n} item(s) — ⌘Z to undo"),
                        );
                        core.refresh_open_panes();
                    } else {
                        core.show_toast(ToastLevel::Info, "No filenames changed".to_owned());
                    }
                }
                Err(err) => {
                    core.show_toast(ToastLevel::Error, format!("Batch rename failed: {err}"));
                }
            }
        });
    }

    fn spawn_extract_archive(self: &Arc<Self>, archive: VfsPath, into_subfolder: bool) {
        let Some(parent) = archive.parent() else {
            return;
        };
        let dest = if into_subfolder {
            let fname = archive.file_name();
            let stem = strip_archive_ext(fname);
            core_ops::resolve_conflict_path(&parent, stem, ConflictPolicy::KeepBoth)
                .unwrap_or_else(|| parent.join(stem))
        } else {
            parent
        };
        let job_id = self.alloc_job_id();
        let core = Arc::clone(self);
        let core_prog = Arc::clone(self);
        self.handle.spawn(async move {
            let res = core_ops::extract_archive(
                job_id,
                archive,
                dest,
                CancellationToken::new(),
                move |prog| {
                    if let Ok(mut g) = core_prog.inner.lock() {
                        let _ = g
                            .state
                            .dispatch(Action::UpsertTransferJob(TransferJobSummary {
                                id: prog.job_id,
                                title: prog.title,
                                subtitle: prog.subtitle,
                                progress: prog.progress,
                                bytes_per_sec: prog.bytes_per_sec,
                                paused: false,
                            }));
                    }
                    core_prog.callback.notify();
                },
            )
            .await;
            if let Ok(mut g) = core.inner.lock() {
                let _ = g.state.dispatch(Action::RemoveTransferJob(job_id));
            }
            match res {
                Ok(out_dir) => {
                    core.show_toast(
                        ToastLevel::Success,
                        format!("Extracted to {}", out_dir.file_name()),
                    );
                    core.refresh_open_panes();
                }
                Err(err) => {
                    core.show_toast(ToastLevel::Error, format!("Extract failed: {err}"));
                }
            }
        });
    }

    fn spawn_compress_selection(self: &Arc<Self>, pane: PaneId, custom_name: Option<String>) {
        let info = self.inner.lock().ok().and_then(|g| {
            let tab = g.state.pane(pane).active()?;
            if tab.path.is_virtual() || tab.path.is_archive() || tab.selected_entries.is_empty() {
                return None;
            }
            let sources: Vec<VfsPath> = tab
                .selected_entries
                .iter()
                .map(|&idx| tab.path.join(tab.snapshot.name(idx)))
                .collect();
            let zip_name = custom_name.unwrap_or_else(|| {
                if sources.len() == 1 {
                    format!("{}.zip", sources[0].file_name())
                } else {
                    format!("{}_archive.zip", tab.path.file_name())
                }
            });
            let dest_zip = tab.path.join(&zip_name);
            Some((sources, dest_zip))
        });
        let Some((sources, dest_zip)) = info else {
            return;
        };
        let job_id = self.alloc_job_id();
        let core = Arc::clone(self);
        let core_prog = Arc::clone(self);
        self.handle.spawn(async move {
            let res = core_ops::compress_to_zip(
                job_id,
                sources,
                dest_zip,
                CancellationToken::new(),
                move |prog| {
                    if let Ok(mut g) = core_prog.inner.lock() {
                        let _ = g
                            .state
                            .dispatch(Action::UpsertTransferJob(TransferJobSummary {
                                id: prog.job_id,
                                title: prog.title,
                                subtitle: prog.subtitle,
                                progress: prog.progress,
                                bytes_per_sec: prog.bytes_per_sec,
                                paused: false,
                            }));
                    }
                    core_prog.callback.notify();
                },
            )
            .await;
            if let Ok(mut g) = core.inner.lock() {
                let _ = g.state.dispatch(Action::RemoveTransferJob(job_id));
            }
            match res {
                Ok(created) => {
                    let name = created.file_name().to_owned();
                    if let Ok(mut g) = core.inner.lock() {
                        g.wal.record(WalEntry::Copy {
                            created: vec![created],
                        });
                    }
                    core.show_toast(ToastLevel::Success, format!("Created {name}"));
                    core.refresh_open_panes();
                }
                Err(err) => {
                    core.show_toast(ToastLevel::Error, format!("Compress failed: {err}"));
                }
            }
        });
    }

    fn selected_paths_in_pane(&self, pane: PaneId) -> Option<(VfsPath, Vec<VfsPath>)> {
        let g = self.inner.lock().ok()?;
        let tab = g.state.pane(pane).active()?;
        if tab.path.is_virtual() || tab.path.is_archive() {
            return None;
        }
        let paths: Vec<VfsPath> = tab
            .selected_entries
            .iter()
            .map(|&idx| tab.path.join(tab.snapshot.name(idx)))
            .collect();
        Some((tab.path.clone(), paths))
    }

    fn alloc_job_id(&self) -> u64 {
        if let Ok(mut g) = self.inner.lock() {
            let id = g.next_job_id;
            g.next_job_id = g.next_job_id.saturating_add(1);
            id
        } else {
            1
        }
    }
}

fn action_mutates_rows(action: &Action) -> Option<Option<PaneId>> {
    match action {
        Action::Navigate { pane, .. }
        | Action::GoBack(pane)
        | Action::GoForward(pane)
        | Action::GoUp(pane)
        | Action::Refresh(pane)
        | Action::RefreshOrStop(pane)
        | Action::NewTab { pane, .. }
        | Action::CloseTab { pane, .. }
        | Action::SelectTab { pane, .. }
        | Action::SetSort { pane, .. }
        | Action::ToggleFoldersFirst(pane)
        | Action::SetFilterQuery { pane, .. }
        | Action::ToggleShowHidden(pane)
        | Action::DoubleClickRow { pane, .. }
        | Action::MiddleClickRow { pane, .. }
        | Action::ActivateFocusedRow(pane)
        | Action::FolderSizeComputed { pane, .. } => Some(Some(*pane)),
        Action::ToggleDualPane
        | Action::ReopenClosedTab
        | Action::CommitAddressEdit
        | Action::CommitPaletteSelection => Some(None),
        _ => None,
    }
}

fn strip_archive_ext(name: &str) -> &str {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".tar.gz") && name.len() > 7 {
        &name[..name.len() - 7]
    } else if let Some(dot) = name.rfind('.') {
        if dot > 0 {
            &name[..dot]
        } else {
            name
        }
    } else {
        name
    }
}

fn pins_file_path() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("FolioTrail")
            .join("pins.json"),
    )
}

fn load_pinned_folders() -> Vec<PinnedFolder> {
    let Some(path) = pins_file_path() else {
        return Vec::new();
    };
    let Ok(bytes) = std::fs::read(path) else {
        return Vec::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn save_pinned_folders(pins: &[PinnedFolder]) {
    let Some(path) = pins_file_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_vec_pretty(pins) {
        let _ = std::fs::write(path, json);
    }
}

/// JSON-serializable action DTO sent from Swift (`app-mac`) to Rust (`core-state`).
#[derive(Debug, Deserialize)]
#[serde(tag = "type")]
enum FfiAction {
    ActivatePane {
        pane: FfiPane,
    },
    ToggleDualPane,
    ToggleSidebar,
    ResizeSidebar {
        width: f32,
    },
    TogglePreviewPane,
    ToggleQuickPreview,
    ToggleTheme,
    SetTheme {
        dark: bool,
    },
    CycleDensity,
    SetDensity {
        density: String,
    },
    CycleViewMode,
    SetViewMode {
        mode: String,
    },
    NewTab {
        pane: FfiPane,
        path: String,
    },
    CloseTab {
        pane: FfiPane,
        tab_id: u64,
    },
    ReopenClosedTab,
    SelectTab {
        pane: FfiPane,
        tab_id: u64,
    },
    Navigate {
        pane: FfiPane,
        path: String,
    },
    GoBack {
        pane: FfiPane,
    },
    GoForward {
        pane: FfiPane,
    },
    NavigateHistory {
        pane: FfiPane,
        back: bool,
        steps: usize,
    },
    GoUp {
        pane: FfiPane,
    },
    RefreshOrStop {
        pane: FfiPane,
    },
    Refresh {
        pane: FfiPane,
    },
    ClickRow {
        pane: FfiPane,
        row: usize,
        ctrl: bool,
        shift: bool,
    },
    DoubleClickRow {
        pane: FfiPane,
        row: usize,
    },
    MiddleClickRow {
        pane: FfiPane,
        row: usize,
    },
    ActivateFocusedRow {
        pane: FfiPane,
    },
    MoveFocus {
        pane: FfiPane,
        delta: isize,
        extend_selection: bool,
    },
    SelectAll {
        pane: FfiPane,
    },
    CopySelection {
        pane: FfiPane,
    },
    CutSelection {
        pane: FfiPane,
    },
    PasteIntoPane {
        pane: FfiPane,
    },
    PasteExternalPaths {
        pane: FfiPane,
        paths: Vec<String>,
        is_cut: bool,
    },
    DropPaths {
        target_dir: String,
        paths: Vec<String>,
        copy: bool,
    },
    DuplicateSelection {
        pane: FfiPane,
    },
    CopyToOtherPane {
        from_pane: FfiPane,
    },
    MoveToOtherPane {
        from_pane: FfiPane,
    },
    SwapPanes,
    SyncOtherPane {
        from_pane: FfiPane,
    },
    ClearCutClipboard,
    TrashSelection {
        pane: FfiPane,
    },
    ConfirmPermanentDelete {
        pane: FfiPane,
    },
    PermanentDeleteSelection {
        pane: FfiPane,
    },
    CreateNewFolder {
        pane: FfiPane,
    },
    BatchRename {
        pairs: Vec<(String, String)>,
    },
    ExtractArchive {
        archive_path: String,
        into_subfolder: bool,
    },
    CompressSelection {
        pane: FfiPane,
        archive_name: Option<String>,
    },
    PinFolder {
        path: String,
        label: Option<String>,
    },
    UnpinFolder {
        path: String,
    },
    EjectVolume {
        path: String,
    },
    OpenWithApp {
        path: String,
        app_name: String,
    },
    RevealInFinder {
        path: String,
    },
    RequestUndo,
    RequestRedo,
    OpenProperties {
        pane: FfiPane,
    },
    LaunchTerminal {
        pane: FfiPane,
    },
    SetSort {
        pane: FfiPane,
        key: FfiSortKey,
    },
    SetFilterQuery {
        pane: FfiPane,
        query: String,
    },
    ToggleShowHidden {
        pane: FfiPane,
    },
    StartInlineRename {
        pane: FfiPane,
    },
    UpdateRenameText {
        text: String,
        cursor_char: usize,
    },
    CommitInlineRename,
    ChainInlineRename {
        forward: bool,
    },
    CancelInlineRename,
    BeginAddressEdit {
        pane: FfiPane,
    },
    UpdateAddressText {
        text: String,
        cursor_char: usize,
    },
    CommitAddressEdit,
    CancelAddressEdit,
    OpenCommandPalette,
    UpdatePaletteQuery {
        query: String,
    },
    MovePaletteSelection {
        delta: isize,
    },
    CommitPaletteSelection,
    DismissCommandPalette,
    ToggleTransferDrawer,
    DismissToast,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum FfiPane {
    Left,
    Right,
}

impl From<FfiPane> for PaneId {
    fn from(p: FfiPane) -> Self {
        match p {
            FfiPane::Left => Self::Left,
            FfiPane::Right => Self::Right,
        }
    }
}

impl From<PaneId> for FfiPane {
    fn from(p: PaneId) -> Self {
        match p {
            PaneId::Left => Self::Left,
            PaneId::Right => Self::Right,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum FfiSortKey {
    Name,
    Size,
    Modified,
    Extension,
}

impl From<FfiSortKey> for SortKey {
    fn from(k: FfiSortKey) -> Self {
        match k {
            FfiSortKey::Name => Self::Name,
            FfiSortKey::Size => Self::Size,
            FfiSortKey::Modified => Self::Modified,
            FfiSortKey::Extension => Self::Extension,
        }
    }
}

impl From<SortKey> for FfiSortKey {
    fn from(k: SortKey) -> Self {
        match k {
            SortKey::Name => Self::Name,
            SortKey::Size => Self::Size,
            SortKey::Modified => Self::Modified,
            SortKey::Extension => Self::Extension,
        }
    }
}

impl FtEngineCore {
    fn handle_ffi_action(self: &Arc<Self>, dto: FfiAction) {
        match dto {
            FfiAction::LaunchTerminal { pane } => {
                let cwd = self
                    .inner
                    .lock()
                    .ok()
                    .and_then(|g| g.state.pane(pane.into()).active().map(|t| t.path.clone()));
                if let Some(cwd) = cwd {
                    self.execute_effects(vec![Effect::LaunchTerminal {
                        shell: "terminal".to_owned(),
                        cwd,
                    }]);
                }
            }
            FfiAction::SetDensity { density } => {
                let d = match density.to_ascii_lowercase().as_str() {
                    "compact" => RowDensity::Compact,
                    "comfortable" => RowDensity::Comfortable,
                    _ => RowDensity::Default,
                };
                self.dispatch(Action::SetDensity(d));
            }
            FfiAction::SetViewMode { mode } => {
                let vm = match mode.to_ascii_lowercase().as_str() {
                    "grid" => ViewMode::Grid,
                    "gallery" => ViewMode::Gallery,
                    _ => ViewMode::Details,
                };
                self.dispatch(Action::SetViewMode(vm));
            }
            FfiAction::NavigateHistory { pane, back, steps } => {
                let count = steps.clamp(1, 20);
                for _ in 0..count {
                    if back {
                        self.dispatch(Action::GoBack(pane.into()));
                    } else {
                        self.dispatch(Action::GoForward(pane.into()));
                    }
                }
            }
            FfiAction::BatchRename { pairs } => {
                let mapped: Vec<(VfsPath, VfsPath)> = pairs
                    .into_iter()
                    .map(|(f, t)| (VfsPath::from_raw(&f), VfsPath::from_raw(&t)))
                    .collect();
                self.spawn_batch_rename(mapped);
            }
            FfiAction::ExtractArchive {
                archive_path,
                into_subfolder,
            } => {
                let raw = VfsPath::from_raw(&archive_path);
                let host = if raw.is_archive() {
                    raw.archive_host_path().unwrap_or(raw)
                } else {
                    raw
                };
                self.spawn_extract_archive(host, into_subfolder);
            }
            FfiAction::CompressSelection { pane, archive_name } => {
                self.spawn_compress_selection(pane.into(), archive_name);
            }
            FfiAction::DuplicateSelection { pane } => {
                if let Some((dir, paths)) = self.selected_paths_in_pane(pane.into()) {
                    if !paths.is_empty() {
                        self.spawn_copy_job(paths, dir);
                    }
                }
            }
            FfiAction::CopyToOtherPane { from_pane } => {
                let src_pane: PaneId = from_pane.into();
                let dst_pane = src_pane.other();
                let dest_dir = self.inner.lock().ok().and_then(|g| {
                    if !g.state.dual_pane {
                        return None;
                    }
                    g.state
                        .pane(dst_pane)
                        .active()
                        .filter(|t| !t.path.is_virtual() && !t.path.is_archive())
                        .map(|t| t.path.clone())
                });
                if let (Some(dest), Some((_, sources))) =
                    (dest_dir, self.selected_paths_in_pane(src_pane))
                {
                    if !sources.is_empty() {
                        self.spawn_copy_job(sources, dest);
                    }
                } else {
                    self.show_toast(
                        ToastLevel::Info,
                        "Open Split Pane (⌘\\) to copy to the other pane".to_owned(),
                    );
                }
            }
            FfiAction::MoveToOtherPane { from_pane } => {
                let src_pane: PaneId = from_pane.into();
                let dst_pane = src_pane.other();
                let dest_dir = self.inner.lock().ok().and_then(|g| {
                    if !g.state.dual_pane {
                        return None;
                    }
                    g.state
                        .pane(dst_pane)
                        .active()
                        .filter(|t| !t.path.is_virtual() && !t.path.is_archive())
                        .map(|t| t.path.clone())
                });
                if let (Some(dest), Some((_, sources))) =
                    (dest_dir, self.selected_paths_in_pane(src_pane))
                {
                    if !sources.is_empty() {
                        self.spawn_move_job(sources, dest);
                    }
                } else {
                    self.show_toast(
                        ToastLevel::Info,
                        "Open Split Pane (⌘\\) to move to the other pane".to_owned(),
                    );
                }
            }
            FfiAction::SwapPanes => {
                let paths = self.inner.lock().ok().and_then(|g| {
                    if !g.state.dual_pane {
                        return None;
                    }
                    let l = g.state.pane(PaneId::Left).active()?.path.clone();
                    let r = g.state.pane(PaneId::Right).active()?.path.clone();
                    Some((l, r))
                });
                if let Some((l, r)) = paths {
                    self.dispatch(Action::Navigate {
                        pane: PaneId::Left,
                        path: r,
                    });
                    self.dispatch(Action::Navigate {
                        pane: PaneId::Right,
                        path: l,
                    });
                }
            }
            FfiAction::SyncOtherPane { from_pane } => {
                let src: PaneId = from_pane.into();
                let path = self
                    .inner
                    .lock()
                    .ok()
                    .and_then(|g| g.state.pane(src).active().map(|t| t.path.clone()));
                if let Some(p) = path {
                    let is_dual = self
                        .inner
                        .lock()
                        .map(|g| g.state.dual_pane)
                        .unwrap_or(false);
                    if !is_dual {
                        self.dispatch(Action::ToggleDualPane);
                    }
                    self.dispatch(Action::Navigate {
                        pane: src.other(),
                        path: p,
                    });
                }
            }
            FfiAction::DropPaths {
                target_dir,
                paths,
                copy,
            } => {
                let dest = VfsPath::from_raw(&target_dir);
                let srcs: Vec<VfsPath> = paths.iter().map(|p| VfsPath::from_raw(p)).collect();
                if copy {
                    self.spawn_copy_job(srcs, dest);
                } else {
                    self.spawn_move_job(srcs, dest);
                }
            }
            FfiAction::PasteExternalPaths {
                pane,
                paths,
                is_cut,
            } => {
                let dest = self.inner.lock().ok().and_then(|g| {
                    g.state
                        .pane(pane.into())
                        .active()
                        .filter(|t| !t.path.is_virtual() && !t.path.is_archive())
                        .map(|t| t.path.clone())
                });
                if let Some(dest_dir) = dest {
                    let srcs: Vec<VfsPath> = paths.iter().map(|p| VfsPath::from_raw(p)).collect();
                    if is_cut {
                        self.spawn_move_job(srcs, dest_dir);
                    } else {
                        self.spawn_copy_job(srcs, dest_dir);
                    }
                }
            }
            FfiAction::PinFolder { path, label } => {
                let vp = VfsPath::from_raw(&path);
                let canonical = vp.as_canonical_string();
                let lbl = label.unwrap_or_else(|| vp.file_name().to_owned());
                let updated = if let Ok(mut g) = self.inner.lock() {
                    if !g.pinned_folders.iter().any(|p| p.path == canonical) {
                        g.pinned_folders.push(PinnedFolder {
                            label: lbl.clone(),
                            path: canonical,
                        });
                        save_pinned_folders(&g.pinned_folders);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if updated {
                    self.spawn_sidebar_discovery();
                    self.show_toast(ToastLevel::Success, format!("Pinned \"{lbl}\" to Sidebar"));
                }
            }
            FfiAction::UnpinFolder { path } => {
                let canonical = VfsPath::from_raw(&path).as_canonical_string();
                let removed = if let Ok(mut g) = self.inner.lock() {
                    let before = g.pinned_folders.len();
                    g.pinned_folders.retain(|p| p.path != canonical);
                    if g.pinned_folders.len() != before {
                        save_pinned_folders(&g.pinned_folders);
                        true
                    } else {
                        false
                    }
                } else {
                    false
                };
                if removed {
                    self.spawn_sidebar_discovery();
                    self.show_toast(ToastLevel::Info, "Unpinned from Sidebar".to_owned());
                }
            }
            FfiAction::EjectVolume { path } => {
                let core = Arc::clone(self);
                self.handle.spawn(async move {
                    #[cfg(target_os = "macos")]
                    {
                        let p = path.clone();
                        let res = tokio::task::spawn_blocking(move || {
                            std::process::Command::new("diskutil")
                                .args(["eject", &p])
                                .output()
                        })
                        .await;
                        match res {
                            Ok(Ok(out)) if out.status.success() => {
                                core.show_toast(
                                    ToastLevel::Success,
                                    format!("Safely ejected {path}"),
                                );
                                core.spawn_sidebar_discovery();
                            }
                            Ok(Ok(out)) => {
                                let msg = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                                core.show_toast(
                                    ToastLevel::Warning,
                                    if msg.is_empty() {
                                        format!("Could not eject {path}")
                                    } else {
                                        msg
                                    },
                                );
                            }
                            _ => {
                                core.show_toast(
                                    ToastLevel::Error,
                                    format!("Failed to eject {path}"),
                                );
                            }
                        }
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        let _ = (core, path);
                    }
                });
            }
            FfiAction::OpenWithApp { path, app_name } => {
                self.handle.spawn(async move {
                    #[cfg(target_os = "macos")]
                    {
                        let _ = tokio::task::spawn_blocking(move || {
                            std::process::Command::new("open")
                                .args(["-a", &app_name, &path])
                                .spawn()
                        })
                        .await;
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        let _ = (path, app_name);
                    }
                });
            }
            FfiAction::RevealInFinder { path } => {
                self.handle.spawn(async move {
                    #[cfg(target_os = "macos")]
                    {
                        let _ = tokio::task::spawn_blocking(move || {
                            std::process::Command::new("open")
                                .args(["-R", &path])
                                .spawn()
                        })
                        .await;
                    }
                    #[cfg(not(target_os = "macos"))]
                    {
                        let _ = path;
                    }
                });
            }
            other => {
                self.dispatch(other.into_core());
            }
        }
    }
}

impl FfiAction {
    fn into_core(self) -> Action {
        match self {
            Self::ActivatePane { pane } => Action::ActivatePane(pane.into()),
            Self::ToggleDualPane => Action::ToggleDualPane,
            Self::ToggleSidebar => Action::ToggleSidebar,
            Self::ResizeSidebar { width } => Action::ResizeSidebar(width),
            Self::TogglePreviewPane => Action::TogglePreviewPane,
            Self::ToggleQuickPreview => Action::ToggleQuickPreview,
            Self::ToggleTheme => Action::ToggleTheme,
            Self::SetTheme { dark } => Action::SetTheme(if dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            }),
            Self::CycleDensity => Action::CycleDensity,
            Self::CycleViewMode => Action::CycleViewMode,
            Self::NewTab { pane, path } => Action::NewTab {
                pane: pane.into(),
                path: VfsPath::from_raw(&path),
            },
            Self::CloseTab { pane, tab_id } => Action::CloseTab {
                pane: pane.into(),
                tab_id: TabId(tab_id),
            },
            Self::ReopenClosedTab => Action::ReopenClosedTab,
            Self::SelectTab { pane, tab_id } => Action::SelectTab {
                pane: pane.into(),
                tab_id: TabId(tab_id),
            },
            Self::Navigate { pane, path } => Action::Navigate {
                pane: pane.into(),
                path: VfsPath::from_raw(&path),
            },
            Self::GoBack { pane } => Action::GoBack(pane.into()),
            Self::GoForward { pane } => Action::GoForward(pane.into()),
            Self::GoUp { pane } => Action::GoUp(pane.into()),
            Self::RefreshOrStop { pane } => Action::RefreshOrStop(pane.into()),
            Self::Refresh { pane } => Action::Refresh(pane.into()),
            Self::ClickRow {
                pane,
                row,
                ctrl,
                shift,
            } => Action::ClickRow {
                pane: pane.into(),
                row,
                ctrl,
                shift,
            },
            Self::DoubleClickRow { pane, row } => Action::DoubleClickRow {
                pane: pane.into(),
                row,
            },
            Self::MiddleClickRow { pane, row } => Action::MiddleClickRow {
                pane: pane.into(),
                row,
            },
            Self::ActivateFocusedRow { pane } => Action::ActivateFocusedRow(pane.into()),
            Self::MoveFocus {
                pane,
                delta,
                extend_selection,
            } => Action::MoveFocus {
                pane: pane.into(),
                delta,
                extend_selection,
            },
            Self::SelectAll { pane } => Action::SelectAll(pane.into()),
            Self::CopySelection { pane } => Action::CopySelection(pane.into()),
            Self::CutSelection { pane } => Action::CutSelection(pane.into()),
            Self::PasteIntoPane { pane } => Action::PasteIntoPane(pane.into()),
            Self::ClearCutClipboard => Action::ClearCutClipboard,
            Self::TrashSelection { pane } => Action::TrashSelection(pane.into()),
            Self::ConfirmPermanentDelete { pane } => Action::ConfirmPermanentDelete(pane.into()),
            Self::PermanentDeleteSelection { pane } => {
                Action::PermanentDeleteSelection(pane.into())
            }
            Self::CreateNewFolder { pane } => Action::CreateNewFolder(pane.into()),
            Self::RequestUndo => Action::RequestUndo,
            Self::RequestRedo => Action::RequestRedo,
            Self::OpenProperties { pane } => Action::OpenProperties(pane.into()),
            Self::SetSort { pane, key } => Action::SetSort {
                pane: pane.into(),
                key: key.into(),
            },
            Self::SetFilterQuery { pane, query } => Action::SetFilterQuery {
                pane: pane.into(),
                query,
            },
            Self::ToggleShowHidden { pane } => Action::ToggleShowHidden(pane.into()),
            Self::StartInlineRename { pane } => Action::StartInlineRename(pane.into()),
            Self::UpdateRenameText { text, cursor_char } => {
                Action::UpdateRenameText { text, cursor_char }
            }
            Self::CommitInlineRename => Action::CommitInlineRename,
            Self::ChainInlineRename { forward } => Action::ChainInlineRename { forward },
            Self::CancelInlineRename => Action::CancelInlineRename,
            Self::BeginAddressEdit { pane } => Action::BeginAddressEdit(pane.into()),
            Self::UpdateAddressText { text, cursor_char } => {
                Action::UpdateAddressText { text, cursor_char }
            }
            Self::CommitAddressEdit => Action::CommitAddressEdit,
            Self::CancelAddressEdit => Action::CancelAddressEdit,
            Self::OpenCommandPalette => Action::OpenCommandPalette {
                backend_label: core_index::detect_preferred_backend().label().to_owned(),
            },
            Self::UpdatePaletteQuery { query } => Action::UpdatePaletteQuery(query),
            Self::MovePaletteSelection { delta } => Action::MovePaletteSelection(delta),
            Self::CommitPaletteSelection => Action::CommitPaletteSelection,
            Self::DismissCommandPalette => Action::DismissCommandPalette,
            Self::ToggleTransferDrawer => Action::ToggleTransferDrawer,
            Self::DismissToast => Action::DismissToast,
            // Handled directly inside `handle_ffi_action`
            Self::LaunchTerminal { pane }
            | Self::DuplicateSelection { pane }
            | Self::CompressSelection { pane, .. }
            | Self::PasteExternalPaths { pane, .. } => Action::ActivatePane(pane.into()),
            Self::SetDensity { .. }
            | Self::SetViewMode { .. }
            | Self::NavigateHistory { .. }
            | Self::BatchRename { .. }
            | Self::ExtractArchive { .. }
            | Self::CopyToOtherPane { .. }
            | Self::MoveToOtherPane { .. }
            | Self::SwapPanes
            | Self::SyncOtherPane { .. }
            | Self::DropPaths { .. }
            | Self::PinFolder { .. }
            | Self::UnpinFolder { .. }
            | Self::EjectVolume { .. }
            | Self::OpenWithApp { .. }
            | Self::RevealInFinder { .. } => Action::DismissToast,
        }
    }
}

#[derive(Serialize)]
struct RgbaDto {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

impl From<Rgba> for RgbaDto {
    fn from(c: Rgba) -> Self {
        Self {
            r: c.r,
            g: c.g,
            b: c.b,
            a: c.a,
        }
    }
}

#[derive(Serialize)]
struct ThemeTokensDto {
    dark: bool,
    surface_backdrop: RgbaDto,
    surface_canvas: RgbaDto,
    surface_input: RgbaDto,
    surface_elevated: RgbaDto,
    surface_hover: RgbaDto,
    surface_selected: RgbaDto,
    surface_selected_unfocused: RgbaDto,
    border_subtle: RgbaDto,
    border_strong: RgbaDto,
    text_primary: RgbaDto,
    text_secondary: RgbaDto,
    text_muted: RgbaDto,
    accent_primary: RgbaDto,
    status_success: RgbaDto,
    status_warning: RgbaDto,
    status_danger: RgbaDto,
    icon_folder: RgbaDto,
    icon_code: RgbaDto,
    icon_media: RgbaDto,
    icon_archive: RgbaDto,
    icon_pdf: RgbaDto,
    spacing_4: f32,
    spacing_8: f32,
    spacing_12: f32,
    radius_sm: f32,
    radius_md: f32,
    titlebar_height: f32,
    toolbar_height: f32,
    status_bar_height: f32,
    sidebar_default_width: f32,
}

impl From<ThemeTokens> for ThemeTokensDto {
    fn from(t: ThemeTokens) -> Self {
        let c = t.colors;
        Self {
            dark: t.mode == ThemeMode::Dark,
            surface_backdrop: c.surface_backdrop.into(),
            surface_canvas: c.surface_canvas.into(),
            surface_input: c.surface_input.into(),
            surface_elevated: c.surface_elevated.into(),
            surface_hover: c.surface_hover.into(),
            surface_selected: c.surface_selected.into(),
            surface_selected_unfocused: c.surface_selected_unfocused.into(),
            border_subtle: c.border_subtle.into(),
            border_strong: c.border_strong.into(),
            text_primary: c.text_primary.into(),
            text_secondary: c.text_secondary.into(),
            text_muted: c.text_muted.into(),
            accent_primary: c.accent_primary.into(),
            status_success: c.status_success.into(),
            status_warning: c.status_warning.into(),
            status_danger: c.status_danger.into(),
            icon_folder: c.icon_folder.into(),
            icon_code: c.icon_code.into(),
            icon_media: c.icon_media.into(),
            icon_archive: c.icon_archive.into(),
            icon_pdf: c.icon_pdf.into(),
            spacing_4: Spacing::S4,
            spacing_8: Spacing::S8,
            spacing_12: Spacing::S12,
            radius_sm: Radii::SM,
            radius_md: Radii::MD,
            titlebar_height: ChromeMetrics::TITLEBAR_HEIGHT,
            toolbar_height: ChromeMetrics::TOOLBAR_HEIGHT,
            status_bar_height: ChromeMetrics::STATUS_BAR_HEIGHT,
            sidebar_default_width: ChromeMetrics::SIDEBAR_DEFAULT_WIDTH,
        }
    }
}

#[derive(Serialize)]
struct GitPaneDto {
    branch: String,
    ahead: u32,
    behind: u32,
    dirty_count: usize,
    repo_root: String,
}

#[derive(Serialize)]
struct ViewModelDto {
    left: PaneDto,
    right: Option<PaneDto>,
    active_pane: FfiPane,
    dark_mode: bool,
    density: String,
    row_height: f32,
    view_mode: String,
    sidebar_visible: bool,
    sidebar_width: f32,
    sidebar_entries: Vec<SidebarDto>,
    preview_pane_open: bool,
    preview_snippet: Option<PreviewSnippetDto>,
    toast: Option<ToastDto>,
    focus: String,
    address_edit: Option<String>,
    inline_rename: Option<InlineRenameDto>,
    command_palette: Option<CommandPaletteDto>,
    transfer_jobs: Vec<TransferJobDto>,
    transfer_drawer_open: bool,
    can_undo: bool,
    can_redo: bool,
    undo_label: Option<String>,
    redo_label: Option<String>,
}

#[derive(Serialize)]
struct PaneDto {
    id: FfiPane,
    active: bool,
    rows_revision: u64,
    tabs: Vec<TabChipDto>,
    path: String,
    breadcrumbs: Vec<BreadcrumbDto>,
    sort_key: FfiSortKey,
    sort_asc: bool,
    filter_query: String,
    show_hidden: bool,
    is_archive: bool,
    loading: bool,
    error: Option<String>,
    total_items: usize,
    visible_items: usize,
    selected_count: usize,
    selected_bytes: u64,
    volume_free_bytes: Option<u64>,
    can_go_back: bool,
    can_go_forward: bool,
    can_go_up: bool,
    back_history: Vec<String>,
    forward_history: Vec<String>,
    git: Option<GitPaneDto>,
    selected_rows: Vec<usize>,
    focused_row: Option<usize>,
    cut_rows: Vec<usize>,
    rows: Option<Vec<RowDto>>,
}

#[derive(Serialize)]
struct TabChipDto {
    id: u64,
    title: String,
    active: bool,
    loading: bool,
}

#[derive(Serialize)]
struct BreadcrumbDto {
    label: String,
    path: String,
}

#[derive(Serialize)]
struct RowDto {
    row_index: usize,
    name: String,
    extension: String,
    is_dir: bool,
    is_archive: bool,
    size: u64,
    computed_folder_size: Option<u64>,
    modified_ns: i64,
    cloud_status: String,
    git_status: Option<String>,
    selected: bool,
    focused: bool,
    is_cut: bool,
}

#[derive(Serialize)]
struct SidebarDto {
    section: String,
    label: String,
    path: String,
    icon: String,
    online: bool,
    usage_ratio: Option<f32>,
    is_custom_pin: bool,
}

#[derive(Serialize)]
struct PreviewSnippetDto {
    path: String,
    text: String,
}

#[derive(Serialize)]
struct ToastDto {
    level: String,
    text: String,
}

#[derive(Serialize)]
struct InlineRenameDto {
    pane: FfiPane,
    original_name: String,
    text: String,
    selection_start: usize,
    selection_end: usize,
}

#[derive(Serialize)]
struct CommandPaletteDto {
    query: String,
    backend_label: String,
    loading: bool,
    selected: usize,
    results: Vec<PaletteHitDto>,
}

#[derive(Serialize)]
struct PaletteHitDto {
    name: String,
    parent: String,
    path: String,
    is_dir: bool,
    size: u64,
}

#[derive(Serialize)]
struct TransferJobDto {
    id: u64,
    title: String,
    subtitle: String,
    progress: f32,
    bytes_per_sec: u64,
}

#[derive(Serialize)]
struct SubdirDto {
    name: String,
    path: String,
}

fn project_pane(pvm: &PaneViewModel, guard: &EngineInner, known_rev: u64) -> PaneDto {
    let rev = guard.rows_rev(pvm.id);
    let include_rows = known_rev != rev;

    let active_tab = guard.state.pane(pvm.id).active();
    let active_tab_id = active_tab.map(|t| t.id);
    let show_hidden = active_tab.is_some_and(|t| t.filter.show_hidden);
    let back_history: Vec<String> = active_tab
        .map(|t| {
            t.back_stack
                .iter()
                .rev()
                .take(12)
                .map(VfsPath::as_canonical_string)
                .collect()
        })
        .unwrap_or_default();
    let forward_history: Vec<String> = active_tab
        .map(|t| {
            t.forward_stack
                .iter()
                .rev()
                .take(12)
                .map(VfsPath::as_canonical_string)
                .collect()
        })
        .unwrap_or_default();

    let git_repo = active_tab_id.and_then(|tid| {
        guard
            .git_statuses
            .get(&(pvm.id, tid))
            .filter(|(p, _)| *p == pvm.path)
            .map(|(_, st)| st)
    });

    let cap = pvm.visible_items.min(25_000);
    let mut selected_rows = Vec::with_capacity(pvm.selected_count.min(cap));
    let mut cut_rows = Vec::new();
    let mut focused_row = None;

    let rows = if include_rows {
        let mut out = Vec::with_capacity(cap);
        for r in 0..cap {
            if let Some(row) = pvm.visible_row(r) {
                if row.selected {
                    selected_rows.push(r);
                }
                if row.focused {
                    focused_row = Some(r);
                }
                if row.is_cut {
                    cut_rows.push(r);
                }
                let is_dir = row.kind.is_dir_like();
                let is_archive = !is_dir && VfsPath::is_supported_archive_name(row.name);
                let git_status = git_repo
                    .and_then(|repo| repo.entries.get(row.name))
                    .map(|s| s.wire_code().to_owned());
                out.push(RowDto {
                    row_index: row.row_index,
                    name: row.name.to_owned(),
                    extension: row.extension.to_owned(),
                    is_dir,
                    is_archive,
                    size: row.size,
                    computed_folder_size: row.computed_folder_size,
                    modified_ns: row.modified_ns,
                    cloud_status: match row.cloud_status {
                        CloudStatus::Local => "local",
                        CloudStatus::Pinned => "pinned",
                        CloudStatus::Hydrated => "hydrated",
                        CloudStatus::Dehydrated => "cloud",
                        CloudStatus::Unknown => "unknown",
                    }
                    .to_owned(),
                    git_status,
                    selected: row.selected,
                    focused: row.focused,
                    is_cut: row.is_cut,
                });
            }
        }
        Some(out)
    } else {
        // Fast O(selected) / O(visible) metadata scan without allocating any Strings!
        if let Some(tab) = active_tab {
            focused_row = tab.focus_row;
            if !tab.selected_entries.is_empty() {
                for (r, &entry_idx) in tab.view_indices.iter().take(cap).enumerate() {
                    if tab.selected_entries.contains(&entry_idx) {
                        selected_rows.push(r);
                    }
                }
            }
            if let Some(cb) = &guard.state.clipboard {
                if cb.mode == core_state::ClipboardMode::Cut && cb.source_dir == tab.path {
                    for (r, &entry_idx) in tab.view_indices.iter().take(cap).enumerate() {
                        if cb.entry_names.contains(tab.snapshot.name(entry_idx)) {
                            cut_rows.push(r);
                        }
                    }
                }
            }
        }
        None
    };

    PaneDto {
        id: pvm.id.into(),
        active: pvm.active,
        rows_revision: rev,
        tabs: pvm
            .tabs
            .iter()
            .map(|t| TabChipDto {
                id: t.id.0,
                title: t.title.clone(),
                active: t.active,
                loading: t.loading,
            })
            .collect(),
        path: pvm.path.as_canonical_string(),
        breadcrumbs: pvm
            .breadcrumbs
            .iter()
            .map(|(label, path)| BreadcrumbDto {
                label: label.clone(),
                path: path.as_canonical_string(),
            })
            .collect(),
        sort_key: pvm.sort.key.into(),
        sort_asc: pvm.sort.direction == SortDirection::Ascending,
        filter_query: pvm.filter_query.clone(),
        show_hidden,
        is_archive: pvm.path.is_archive(),
        loading: pvm.loading,
        error: pvm.error.clone(),
        total_items: pvm.total_items,
        visible_items: pvm.visible_items,
        selected_count: pvm.selected_count,
        selected_bytes: pvm.selected_bytes,
        volume_free_bytes: pvm.volume_free_bytes,
        can_go_back: pvm.can_go_back,
        can_go_forward: pvm.can_go_forward,
        can_go_up: !pvm.path.is_virtual(),
        back_history,
        forward_history,
        git: git_repo.map(|repo| GitPaneDto {
            branch: repo.branch.clone(),
            ahead: repo.ahead,
            behind: repo.behind,
            dirty_count: repo.dirty_count,
            repo_root: repo.repo_root.as_canonical_string(),
        }),
        selected_rows,
        focused_row,
        cut_rows,
        rows,
    }
}

fn project_vm(
    vm: &ViewModel,
    guard: &EngineInner,
    known_left_rev: u64,
    known_right_rev: u64,
) -> ViewModelDto {
    ViewModelDto {
        left: project_pane(&vm.left, guard, known_left_rev),
        right: vm
            .right
            .as_ref()
            .map(|r| project_pane(r, guard, known_right_rev)),
        active_pane: vm.active_pane.into(),
        dark_mode: vm.theme == ThemeMode::Dark,
        density: vm.density.label().to_owned(),
        row_height: vm.density.row_height(),
        view_mode: match vm.view_mode {
            ViewMode::Details => "details",
            ViewMode::Grid => "grid",
            ViewMode::Gallery => "gallery",
        }
        .to_owned(),
        sidebar_visible: vm.sidebar_visible,
        sidebar_width: vm.sidebar_width,
        sidebar_entries: vm
            .sidebar_entries
            .iter()
            .map(|e| {
                let canonical = e.path.as_canonical_string();
                let is_custom_pin = guard.pinned_folders.iter().any(|p| p.path == canonical);
                SidebarDto {
                    section: match e.section {
                        SidebarSection::Pinned => "pinned",
                        SidebarSection::Drives => "drives",
                        SidebarSection::CloudAndNetwork => "network",
                    }
                    .to_owned(),
                    label: e.label.clone(),
                    path: canonical,
                    icon: format!("{:?}", e.icon).to_lowercase(),
                    online: e.online,
                    usage_ratio: e.usage_ratio(),
                    is_custom_pin,
                }
            })
            .collect(),
        preview_pane_open: vm.preview_pane_open,
        preview_snippet: vm.preview_snippet.as_ref().map(|s| PreviewSnippetDto {
            path: s.path.as_canonical_string(),
            text: s.text.clone(),
        }),
        toast: vm.toast.as_ref().map(|t| ToastDto {
            level: format!("{:?}", t.level).to_lowercase(),
            text: t.text.clone(),
        }),
        focus: match vm.focus {
            FocusTarget::FileList(_) => "file_list",
            FocusTarget::AddressBar(_) => "address_bar",
            FocusTarget::FilterInput(_) => "filter_input",
            FocusTarget::InlineRename(_) => "inline_rename",
            FocusTarget::ContextMenu => "context_menu",
            FocusTarget::CommandPalette => "command_palette",
            FocusTarget::ModalDialog => "modal",
        }
        .to_owned(),
        address_edit: vm.address_edit.as_ref().map(|a| a.text.clone()),
        inline_rename: vm.inline_rename.as_ref().map(|r| InlineRenameDto {
            pane: r.pane.into(),
            original_name: r.original_name.clone(),
            text: r.text.clone(),
            selection_start: r.selection_start,
            selection_end: r.selection_end,
        }),
        command_palette: vm.command_palette.as_ref().map(|p| CommandPaletteDto {
            query: p.query.clone(),
            backend_label: p.backend_label.clone(),
            loading: p.loading,
            selected: p.selected,
            results: p
                .results
                .iter()
                .map(|h| PaletteHitDto {
                    name: h.path.file_name().to_owned(),
                    parent: h
                        .path
                        .parent()
                        .map(|pp| pp.as_canonical_string())
                        .unwrap_or_default(),
                    path: h.path.as_canonical_string(),
                    is_dir: h.is_dir,
                    size: h.size,
                })
                .collect(),
        }),
        transfer_jobs: vm
            .transfer_jobs
            .iter()
            .map(|j| TransferJobDto {
                id: j.id,
                title: j.title.clone(),
                subtitle: j.subtitle.clone(),
                progress: j.progress,
                bytes_per_sec: j.bytes_per_sec,
            })
            .collect(),
        transfer_drawer_open: vm.transfer_drawer_open,
        can_undo: guard.wal.can_undo(),
        can_redo: guard.wal.can_redo(),
        undo_label: guard.wal.peek_undo_description(),
        redo_label: guard.wal.peek_redo_description(),
    }
}

fn read_opt_cstr(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: Caller passes a valid NUL-terminated UTF-8 C string or NULL.
    let s = unsafe { CStr::from_ptr(ptr) }.to_str().ok()?;
    Some(s.to_owned())
}

fn into_c_json<T: Serialize>(value: &T) -> *mut c_char {
    let Ok(json) = serde_json::to_string(value) else {
        return std::ptr::null_mut();
    };
    match CString::new(json) {
        Ok(cs) => cs.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// Creates a new FolioTrail engine handle for macOS AppKit.
///
/// # Safety
/// - `left_path_utf8` and `right_path_utf8` must be NULL or valid NUL-terminated UTF-8 strings.
/// - `user_data` (if used by `on_invalidate`) must remain valid until `ft_engine_free` completes.
#[no_mangle]
pub unsafe extern "C" fn ft_engine_new(
    left_path_utf8: *const c_char,
    right_path_utf8: *const c_char,
    on_invalidate: FtInvalidateCallback,
    user_data: *mut c_void,
) -> *mut FtEngine {
    let res = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let default_home = std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .unwrap_or_else(|_| "/".to_owned());
        let left = read_opt_cstr(left_path_utf8)
            .map(|s| VfsPath::from_raw(&s))
            .unwrap_or_else(|| VfsPath::from_raw(&default_home));
        let right = read_opt_cstr(right_path_utf8)
            .map(|s| VfsPath::from_raw(&s))
            .unwrap_or_else(|| VfsPath::from_raw(&default_home));
        let sink = CallbackSink {
            func: on_invalidate,
            user_data: user_data as usize,
        };
        FtEngine::create(left, right, sink)
            .map(|eng| Box::into_raw(Box::new(eng)))
            .unwrap_or(std::ptr::null_mut())
    }));
    res.unwrap_or(std::ptr::null_mut())
}

/// Frees a FolioTrail engine handle. Safe to call with NULL.
///
/// # Safety
/// - `engine` must be NULL or a pointer previously returned by `ft_engine_new` that has not
///   already been freed.
#[no_mangle]
pub unsafe extern "C" fn ft_engine_free(engine: *mut FtEngine) {
    if engine.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `engine` was created by `ft_engine_new` via `Box::into_raw`.
        let boxed = unsafe { Box::from_raw(engine) };
        if let Ok(mut g) = boxed.core.inner.lock() {
            for (_, tok) in g.in_flight.drain() {
                tok.cancel();
            }
            for (_, tok) in g.folder_size_cancels.drain() {
                tok.cancel();
            }
            for (_, tok) in g.git_cancels.drain() {
                tok.cancel();
            }
            if let Some(tok) = g.search_cancel.take() {
                tok.cancel();
            }
        }
        drop(boxed);
    }));
}

/// Dispatches a JSON-encoded action into the engine.
///
/// # Safety
/// - `engine` must be a valid pointer returned by `ft_engine_new`.
/// - `action_json_utf8` must be a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn ft_engine_dispatch_json(
    engine: *mut FtEngine,
    action_json_utf8: *const c_char,
) -> bool {
    if engine.is_null() || action_json_utf8.is_null() {
        return false;
    }
    let res = std::panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Pointer checked non-null and owned by caller during this call.
        let eng = unsafe { &*engine };
        let Some(raw) = read_opt_cstr(action_json_utf8) else {
            return false;
        };
        let Ok(dto) = serde_json::from_str::<FfiAction>(&raw) else {
            return false;
        };
        eng.core.handle_ffi_action(dto);
        true
    }));
    res.unwrap_or(false)
}

/// Returns a newly allocated UTF-8 JSON snapshot of the immutable `ViewModel` (always includes rows).
///
/// # Safety
/// - `engine` must be a valid pointer returned by `ft_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ft_engine_view_model_json(engine: *mut FtEngine) -> *mut c_char {
    // SAFETY: Caller upholds the same contract as `ft_engine_view_model_delta_json`.
    unsafe { ft_engine_view_model_delta_json(engine, 0, 0) }
}

/// Returns a delta-encoded UTF-8 JSON snapshot of the immutable `ViewModel`.
/// Omits `rows` (`null`) for any pane whose `rows_revision` matches `known_*_rev`.
///
/// # Safety
/// - `engine` must be a valid pointer returned by `ft_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ft_engine_view_model_delta_json(
    engine: *mut FtEngine,
    known_left_rev: u64,
    known_right_rev: u64,
) -> *mut c_char {
    if engine.is_null() {
        return std::ptr::null_mut();
    }
    let res = std::panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Pointer checked non-null and owned by caller during this call.
        let eng = unsafe { &*engine };
        let Ok(g) = eng.core.inner.lock() else {
            return std::ptr::null_mut();
        };
        let vm = g.state.view_model();
        let dto = project_vm(&vm, &g, known_left_rev, known_right_rev);
        into_c_json(&dto)
    }));
    res.unwrap_or(std::ptr::null_mut())
}

/// Lists immediate subdirectories of `path_utf8` as JSON `[{"name","path"}]` for breadcrumb menus.
///
/// # Safety
/// - `path_utf8` must be a valid NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn ft_list_subdirs_json(path_utf8: *const c_char) -> *mut c_char {
    if path_utf8.is_null() {
        return std::ptr::null_mut();
    }
    let res = std::panic::catch_unwind(AssertUnwindSafe(|| {
        let Some(raw) = read_opt_cstr(path_utf8) else {
            return std::ptr::null_mut();
        };
        let vp = VfsPath::from_raw(&raw);
        let mut dirs: Vec<SubdirDto> = Vec::new();
        if !vp.is_virtual() && !vp.is_archive() {
            if let Ok(rd) = std::fs::read_dir(vp.to_platform_display(false)) {
                for entry in rd.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with('.') {
                        continue;
                    }
                    if std::fs::metadata(entry.path()).is_ok_and(|m| m.is_dir()) {
                        let child_path = vp.join(&name).as_canonical_string();
                        dirs.push(SubdirDto {
                            name,
                            path: child_path,
                        });
                    }
                    if dirs.len() >= 120 {
                        break;
                    }
                }
            }
        }
        dirs.sort_by(|a, b| core_model::natural_cmp(&a.name, &b.name));
        into_c_json(&dirs)
    }));
    res.unwrap_or(std::ptr::null_mut())
}

/// Returns a newly allocated UTF-8 JSON snapshot of `ui-tokens` (`ThemeTokens`).
#[no_mangle]
pub extern "C" fn ft_engine_theme_tokens_json(dark_mode: bool) -> *mut c_char {
    let res = std::panic::catch_unwind(|| {
        let mode = if dark_mode {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        let dto = ThemeTokensDto::from(ThemeTokens::for_mode(mode));
        into_c_json(&dto)
    });
    res.unwrap_or(std::ptr::null_mut())
}

/// Frees a UTF-8 C string returned by `ft_engine_*_json`. Safe to call with NULL.
///
/// # Safety
/// - `ptr` must be NULL or a pointer previously returned by `ft_engine_*_json` that has not
///   already been freed.
#[no_mangle]
pub unsafe extern "C" fn ft_string_free(ptr: *mut c_char) {
    if ptr.is_null() {
        return;
    }
    let _ = std::panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `ptr` was allocated by `CString::into_raw` inside `into_c_json`.
        let _ = unsafe { CString::from_raw(ptr) };
    }));
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use super::*;

    unsafe extern "C" fn count_callback(user_data: *mut c_void) {
        if !user_data.is_null() {
            // SAFETY: Points to stack-allocated `AtomicUsize` outliving the engine in test.
            let counter = &*(user_data as *const AtomicUsize);
            counter.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn c_abi_round_trip_loads_directory_dispatches_actions_and_delta_omits_unchanged_rows(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        std::fs::write(temp.path().join("hello.rs"), b"fn main() {}")?;
        std::fs::create_dir(temp.path().join("sub"))?;

        let left_c = CString::new(temp.path().to_string_lossy().as_ref())?;
        let right_c = CString::new(temp.path().to_string_lossy().as_ref())?;
        let hits = AtomicUsize::new(0);

        // SAFETY: Valid C strings and stack callback user_data outliving the engine.
        let engine = unsafe {
            ft_engine_new(
                left_c.as_ptr(),
                right_c.as_ptr(),
                Some(count_callback),
                std::ptr::addr_of!(hits) as *mut c_void,
            )
        };
        assert!(!engine.is_null());

        // Wait until directory snapshot has finished loading (not just sidebar discovery).
        let mut parsed = serde_json::Value::Null;
        for _ in 0..80 {
            // SAFETY: Valid engine pointer.
            let vm_ptr = unsafe { ft_engine_view_model_json(engine) };
            assert!(!vm_ptr.is_null());
            // SAFETY: Valid C string from `ft_engine_view_model_json`.
            let vm_json = unsafe { CStr::from_ptr(vm_ptr) }.to_str()?.to_owned();
            // SAFETY: Matching free.
            unsafe { ft_string_free(vm_ptr) };

            let val: serde_json::Value = serde_json::from_str(&vm_json)?;
            if val["left"]["visible_items"].as_u64().unwrap_or(0) >= 2 {
                parsed = val;
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }

        let rev = parsed["left"]["rows_revision"].as_u64().unwrap_or(0);
        assert!(rev > 0);
        assert!(parsed["left"]["rows"].is_array());
        assert_eq!(parsed["left"]["visible_items"].as_u64(), Some(2));

        // Selection click does NOT bump rows_revision; delta call omits `rows`
        let click_action = CString::new(
            r#"{"type":"ClickRow","pane":"left","row":0,"ctrl":false,"shift":false}"#,
        )?;
        // SAFETY: Valid engine and C string.
        assert!(unsafe { ft_engine_dispatch_json(engine, click_action.as_ptr()) });

        // SAFETY: Valid engine pointer.
        let delta_ptr = unsafe { ft_engine_view_model_delta_json(engine, rev, 0) };
        assert!(!delta_ptr.is_null());
        // SAFETY: Valid C string.
        let delta_json = unsafe { CStr::from_ptr(delta_ptr) }.to_str()?.to_owned();
        // SAFETY: Matching free.
        unsafe { ft_string_free(delta_ptr) };

        let delta_val: serde_json::Value = serde_json::from_str(&delta_json)?;
        assert!(delta_val["left"]["rows"].is_null());
        assert_eq!(delta_val["left"]["selected_rows"][0], 0);

        // Tokens JSON still exports cleanly
        let tok_ptr = ft_engine_theme_tokens_json(true);
        assert!(!tok_ptr.is_null());
        // SAFETY: Matching free.
        unsafe { ft_string_free(tok_ptr) };

        // SAFETY: Matching free.
        unsafe { ft_engine_free(engine) };
        Ok(())
    }
}
