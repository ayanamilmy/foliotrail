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
use std::sync::{Arc, Mutex};

use core_index::SearchQuery;
use core_model::{CloudStatus, EntryKind, SortDirection, SortKey, VfsPath};
use core_ops::{ConflictPolicy, UndoJournal, WalEntry};
use core_state::{
    Action, AppState, Effect, FocusTarget, PaletteHit, PaneId, PaneViewModel, PreviewSnippet,
    SidebarEntry, SidebarIcon, SidebarSection, TabId, ToastLevel, TransferJobSummary, ViewMode,
    ViewModel,
};
use core_vfs::{LocalVfs, VfsBackend};
use serde::{Deserialize, Serialize};
use tokio::runtime::Runtime;
use tokio_util::sync::CancellationToken;
use ui_tokens::{ChromeMetrics, Radii, Rgba, Spacing, ThemeMode, ThemeTokens};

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

struct EngineInner {
    state: AppState,
    in_flight: HashMap<(PaneId, TabId), CancellationToken>,
    folder_size_cancels: HashMap<(PaneId, TabId), CancellationToken>,
    search_cancel: Option<CancellationToken>,
    wal: UndoJournal,
    next_job_id: u64,
    last_preview_path: Option<VfsPath>,
}

/// Opaque C-ABI engine handle owned by the Swift AppKit shell.
pub struct FtEngine {
    inner: Arc<Mutex<EngineInner>>,
    runtime: Runtime,
    vfs: Arc<LocalVfs>,
    callback: CallbackSink,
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
        let (state, init_effects) = AppState::new(left_start, right_start, None);
        let inner = Arc::new(Mutex::new(EngineInner {
            state,
            in_flight: HashMap::new(),
            folder_size_cancels: HashMap::new(),
            search_cancel: None,
            wal: UndoJournal::new(),
            next_job_id: 1,
            last_preview_path: None,
        }));
        let engine = Self {
            inner,
            runtime,
            vfs: Arc::new(LocalVfs::new()),
            callback,
        };
        engine.spawn_sidebar_discovery();
        engine.execute_effects(init_effects);
        Ok(engine)
    }

    fn spawn_sidebar_discovery(&self) {
        let vfs = Arc::clone(&self.vfs);
        let inner = Arc::clone(&self.inner);
        let cb = self.callback;

        self.runtime.spawn(async move {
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
            }

            let volumes = vfs.list_volumes().await;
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
                icon: SidebarIcon::Drive,
                online: true,
                total_bytes: None,
                free_bytes: None,
            });

            if let Ok(mut guard) = inner.lock() {
                let _ = guard.state.dispatch(Action::SetSidebarEntries(entries));
            }
            cb.notify();
        });
    }

    fn dispatch(&self, action: Action) {
        let effects = {
            let Ok(mut guard) = self.inner.lock() else {
                return;
            };
            guard.state.dispatch(action)
        };
        self.execute_effects(effects);
        self.sync_preview();
    }

    fn sync_preview(&self) {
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
        let inner = Arc::clone(&self.inner);
        let cb = self.callback;
        self.runtime.spawn(async move {
            let snippet = core_ops::read_text_preview(path.clone())
                .await
                .map(|text| PreviewSnippet { path, text });
            if let Ok(mut guard) = inner.lock() {
                let _ = guard.state.dispatch(Action::SetPreviewSnippet(snippet));
            }
            cb.notify();
        });
    }

    fn execute_effects(&self, effects: Vec<Effect>) {
        let mut should_notify = false;

        for effect in effects {
            match effect {
                Effect::LoadDirectory {
                    pane,
                    tab_id,
                    token,
                    path,
                } => {
                    let (cancel, sz_cancel) = {
                        let Ok(mut guard) = self.inner.lock() else {
                            continue;
                        };
                        if let Some(prev) = guard.in_flight.remove(&(pane, tab_id)) {
                            prev.cancel();
                        }
                        if let Some(prev_sz) = guard.folder_size_cancels.remove(&(pane, tab_id)) {
                            prev_sz.cancel();
                        }
                        let c = CancellationToken::new();
                        let s = CancellationToken::new();
                        guard.in_flight.insert((pane, tab_id), c.clone());
                        guard.folder_size_cancels.insert((pane, tab_id), s.clone());
                        (c, s)
                    };

                    let vfs = Arc::clone(&self.vfs);
                    let inner = Arc::clone(&self.inner);
                    let cb = self.callback;

                    self.runtime.spawn(async move {
                        let res = vfs.list_dir(&path, cancel).await;
                        let space = if res.is_ok() && !path.is_virtual() {
                            vfs.query_volume_space(&path).await
                        } else {
                            None
                        };
                        let action = match res {
                            Ok(snapshot) => {
                                let snap_arc = Arc::new(snapshot);
                                if !path.is_virtual() {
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
                                        let inner_sz = Arc::clone(&inner);
                                        tokio::spawn(async move {
                                            core_index::aggregate_folder_sizes_async(
                                                dir_for_sz.clone(),
                                                folders,
                                                sz_cancel,
                                                move |folder_name, size_bytes| {
                                                    if let Ok(mut g) = inner_sz.lock() {
                                                        let _ = g.state.dispatch(
                                                            Action::FolderSizeComputed {
                                                                pane,
                                                                tab_id,
                                                                dir_path: dir_for_sz.clone(),
                                                                folder_name,
                                                                size_bytes,
                                                            },
                                                        );
                                                    }
                                                    cb.notify();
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

                        if let Ok(mut guard) = inner.lock() {
                            let _ = guard.state.dispatch(action);
                        }
                        cb.notify();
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
                    }
                }
                Effect::OpenFile { path } => {
                    let vfs = Arc::clone(&self.vfs);
                    self.runtime.spawn(async move {
                        let _ = vfs.open_default(&path).await;
                    });
                }
                Effect::LaunchTerminal { shell, cwd } => {
                    let vfs = Arc::clone(&self.vfs);
                    self.runtime.spawn(async move {
                        let _ = vfs.launch_terminal(&shell, &cwd).await;
                    });
                }
                Effect::RequestRename {
                    pane,
                    from,
                    new_name,
                } => {
                    let vfs = Arc::clone(&self.vfs);
                    let inner = Arc::clone(&self.inner);
                    let cb = self.callback;
                    self.runtime.spawn(async move {
                        let msg = match vfs.rename(&from, &new_name).await {
                            Ok(to) => {
                                if let Ok(mut g) = inner.lock() {
                                    g.wal.record(WalEntry::Rename {
                                        from: from.clone(),
                                        to: to.clone(),
                                    });
                                }
                                (
                                    ToastLevel::Success,
                                    format!("Renamed to {}", to.file_name()),
                                    true,
                                )
                            }
                            Err(err) => {
                                (ToastLevel::Warning, format!("Rename failed: {err}"), false)
                            }
                        };
                        let follow = if let Ok(mut g) = inner.lock() {
                            let mut eff = g.state.dispatch(Action::ShowToast {
                                level: msg.0,
                                text: msg.1,
                            });
                            if msg.2 {
                                eff.extend(g.state.dispatch(Action::Refresh(pane)));
                            }
                            eff
                        } else {
                            Vec::new()
                        };
                        let _ = follow;
                        cb.notify();
                    });
                }
                Effect::CopyItems { sources, dest_dir } => {
                    let job_id = self.alloc_job_id();
                    let inner = Arc::clone(&self.inner);
                    let inner_prog = Arc::clone(&self.inner);
                    let cb = self.callback;
                    self.runtime.spawn(async move {
                        let res = core_ops::copy_items(
                            job_id,
                            sources,
                            dest_dir,
                            ConflictPolicy::KeepBoth,
                            CancellationToken::new(),
                            move |prog| {
                                if let Ok(mut g) = inner_prog.lock() {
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
                                cb.notify();
                            },
                        )
                        .await;
                        if let Ok(mut g) = inner.lock() {
                            let _ = g.state.dispatch(Action::RemoveTransferJob(job_id));
                            match res {
                                Ok(created) => {
                                    let n = created.len();
                                    if !created.is_empty() {
                                        g.wal.record(WalEntry::Copy { created });
                                    }
                                    let _ = g.state.dispatch(Action::ShowToast {
                                        level: ToastLevel::Success,
                                        text: format!("Copied {n} item(s) — Cmd+Z to undo"),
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
                        cb.notify();
                    });
                }
                Effect::MoveItems { sources, dest_dir } => {
                    let job_id = self.alloc_job_id();
                    let inner = Arc::clone(&self.inner);
                    let inner_prog = Arc::clone(&self.inner);
                    let cb = self.callback;
                    self.runtime.spawn(async move {
                        let res = core_ops::move_items(
                            job_id,
                            sources,
                            dest_dir,
                            ConflictPolicy::KeepBoth,
                            CancellationToken::new(),
                            move |prog| {
                                if let Ok(mut g) = inner_prog.lock() {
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
                                cb.notify();
                            },
                        )
                        .await;
                        if let Ok(mut g) = inner.lock() {
                            let _ = g.state.dispatch(Action::RemoveTransferJob(job_id));
                            match res {
                                Ok(pairs) => {
                                    let n = pairs.len();
                                    if !pairs.is_empty() {
                                        g.wal.record(WalEntry::Move { pairs });
                                    }
                                    let _ = g.state.dispatch(Action::ShowToast {
                                        level: ToastLevel::Success,
                                        text: format!("Moved {n} item(s) — Cmd+Z to undo"),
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
                        cb.notify();
                    });
                }
                Effect::TrashItems { paths, .. } => {
                    let inner = Arc::clone(&self.inner);
                    let cb = self.callback;
                    self.runtime.spawn(async move {
                        let (level, text) = match core_ops::trash_items(paths).await {
                            Ok(n) => (ToastLevel::Success, format!("Moved {n} item(s) to Trash")),
                            Err(err) => (ToastLevel::Warning, format!("Trash failed: {err}")),
                        };
                        if let Ok(mut g) = inner.lock() {
                            let _ = g.state.dispatch(Action::ShowToast { level, text });
                        }
                        cb.notify();
                    });
                }
                Effect::PermanentDeleteItems { paths, .. } => {
                    let inner = Arc::clone(&self.inner);
                    let cb = self.callback;
                    self.runtime.spawn(async move {
                        let (level, text) = match core_ops::delete_permanent_items(paths).await {
                            Ok(n) => (
                                ToastLevel::Warning,
                                format!("Permanently deleted {n} item(s)"),
                            ),
                            Err(err) => (ToastLevel::Error, format!("Delete failed: {err}")),
                        };
                        if let Ok(mut g) = inner.lock() {
                            let _ = g.state.dispatch(Action::ShowToast { level, text });
                        }
                        cb.notify();
                    });
                }
                Effect::CreateNewFolder { parent, .. } => {
                    let inner = Arc::clone(&self.inner);
                    let cb = self.callback;
                    self.runtime.spawn(async move {
                        let res =
                            core_ops::create_unique_folder(parent, "New Folder".to_owned()).await;
                        if let Ok(mut g) = inner.lock() {
                            match res {
                                Ok(created) => {
                                    let name = created.file_name().to_owned();
                                    g.wal.record(WalEntry::CreateDir { path: created });
                                    let _ = g.state.dispatch(Action::ShowToast {
                                        level: ToastLevel::Success,
                                        text: format!("Created folder \"{name}\""),
                                    });
                                }
                                Err(err) => {
                                    let _ = g.state.dispatch(Action::ShowToast {
                                        level: ToastLevel::Error,
                                        text: format!("New folder failed: {err}"),
                                    });
                                }
                            }
                        }
                        cb.notify();
                    });
                }
                Effect::UndoLastOp => {
                    let inner = Arc::clone(&self.inner);
                    let cb = self.callback;
                    self.runtime.spawn(async move {
                        let popped = inner.lock().ok().and_then(|mut g| g.wal.pop_undo().ok());
                        let (level, text) = match popped {
                            Some(entry) => match core_ops::execute_wal_undo(entry).await {
                                Ok(msg) => (ToastLevel::Success, msg),
                                Err(err) => (ToastLevel::Warning, format!("Undo failed: {err}")),
                            },
                            None => (ToastLevel::Info, "Nothing to undo".to_owned()),
                        };
                        if let Ok(mut g) = inner.lock() {
                            let _ = g.state.dispatch(Action::ShowToast { level, text });
                        }
                        cb.notify();
                    });
                }
                Effect::RedoLastOp => {
                    let inner = Arc::clone(&self.inner);
                    let cb = self.callback;
                    self.runtime.spawn(async move {
                        let popped = inner.lock().ok().and_then(|mut g| g.wal.pop_redo().ok());
                        let (level, text) = match popped {
                            Some(entry) => match core_ops::execute_wal_redo(entry).await {
                                Ok(msg) => (ToastLevel::Success, msg),
                                Err(err) => (ToastLevel::Warning, format!("Redo failed: {err}")),
                            },
                            None => (ToastLevel::Info, "Nothing to redo".to_owned()),
                        };
                        if let Ok(mut g) = inner.lock() {
                            let _ = g.state.dispatch(Action::ShowToast { level, text });
                        }
                        cb.notify();
                    });
                }
                Effect::OpenProperties { path } => {
                    self.runtime.spawn(async move {
                        let _ = core_ops::open_properties(path).await;
                    });
                }
                Effect::LoadPreviewText { path } => {
                    let inner = Arc::clone(&self.inner);
                    let cb = self.callback;
                    self.runtime.spawn(async move {
                        let snippet = core_ops::read_text_preview(path.clone())
                            .await
                            .map(|text| PreviewSnippet { path, text });
                        if let Ok(mut g) = inner.lock() {
                            let _ = g.state.dispatch(Action::SetPreviewSnippet(snippet));
                        }
                        cb.notify();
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
                    let inner = Arc::clone(&self.inner);
                    let cb = self.callback;
                    self.runtime.spawn(async move {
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
                            if let Ok(mut g) = inner.lock() {
                                let _ = g.state.dispatch(Action::SetPaletteResults {
                                    token,
                                    backend_label: resp.backend.label().to_owned(),
                                    results,
                                });
                            }
                            cb.notify();
                        }
                    });
                }
                Effect::CopyPathToClipboard { .. }
                | Effect::StartOleDrag { .. }
                | Effect::SyncNativeTheme(_) => {
                    should_notify = true;
                }
                Effect::InvalidateUi => {
                    should_notify = true;
                }
            }
        }

        if should_notify {
            self.callback.notify();
        }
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
    CycleViewMode,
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
    ClearCutClipboard,
    TrashSelection {
        pane: FfiPane,
    },
    PermanentDeleteSelection {
        pane: FfiPane,
    },
    CreateNewFolder {
        pane: FfiPane,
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
            Self::PermanentDeleteSelection { pane } => {
                Action::PermanentDeleteSelection(pane.into())
            }
            Self::CreateNewFolder { pane } => Action::CreateNewFolder(pane.into()),
            Self::RequestUndo => Action::RequestUndo,
            Self::RequestRedo => Action::RequestRedo,
            Self::OpenProperties { pane } => Action::OpenProperties(pane.into()),
            Self::LaunchTerminal { pane } => {
                // Handled directly inside `ft_engine_dispatch_json` using active pane cwd.
                Action::ActivatePane(pane.into())
            }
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
}

#[derive(Serialize)]
struct PaneDto {
    id: FfiPane,
    active: bool,
    tabs: Vec<TabChipDto>,
    path: String,
    breadcrumbs: Vec<BreadcrumbDto>,
    sort_key: FfiSortKey,
    sort_asc: bool,
    filter_query: String,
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
    rows: Vec<RowDto>,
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
    size: u64,
    computed_folder_size: Option<u64>,
    modified_ns: i64,
    cloud_status: String,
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

fn project_pane(pvm: &PaneViewModel) -> PaneDto {
    // Cap JSON projection cleanly to 5,000 rows per frame; virtualized range APIs can paginate beyond.
    let cap = pvm.visible_items.min(5_000);
    let mut rows = Vec::with_capacity(cap);
    for r in 0..cap {
        if let Some(row) = pvm.visible_row(r) {
            rows.push(RowDto {
                row_index: row.row_index,
                name: row.name.to_owned(),
                extension: row.extension.to_owned(),
                is_dir: row.kind.is_dir_like(),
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
                selected: row.selected,
                focused: row.focused,
                is_cut: row.is_cut,
            });
        }
    }

    PaneDto {
        id: pvm.id.into(),
        active: pvm.active,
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
        rows,
    }
}

fn project_vm(vm: &ViewModel) -> ViewModelDto {
    ViewModelDto {
        left: project_pane(&vm.left),
        right: vm.right.as_ref().map(project_pane),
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
            .map(|e| SidebarDto {
                section: match e.section {
                    SidebarSection::Pinned => "pinned",
                    SidebarSection::Drives => "drives",
                    SidebarSection::CloudAndNetwork => "network",
                }
                .to_owned(),
                label: e.label.clone(),
                path: e.path.as_canonical_string(),
                icon: format!("{:?}", e.icon).to_lowercase(),
                online: e.online,
                usage_ratio: e.usage_ratio(),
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
            .unwrap_or_else(VfsPath::volumes_root);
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
        if let Ok(mut g) = boxed.inner.lock() {
            for (_, tok) in g.in_flight.drain() {
                tok.cancel();
            }
            for (_, tok) in g.folder_size_cancels.drain() {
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
        if let FfiAction::LaunchTerminal { pane } = dto {
            let cwd = eng
                .inner
                .lock()
                .ok()
                .and_then(|g| g.state.pane(pane.into()).active().map(|t| t.path.clone()));
            if let Some(cwd) = cwd {
                eng.execute_effects(vec![Effect::LaunchTerminal {
                    shell: "terminal".to_owned(),
                    cwd,
                }]);
            }
            return true;
        }
        eng.dispatch(dto.into_core());
        true
    }));
    res.unwrap_or(false)
}

/// Returns a newly allocated UTF-8 JSON snapshot of the immutable `ViewModel`.
///
/// # Safety
/// - `engine` must be a valid pointer returned by `ft_engine_new`.
#[no_mangle]
pub unsafe extern "C" fn ft_engine_view_model_json(engine: *mut FtEngine) -> *mut c_char {
    if engine.is_null() {
        return std::ptr::null_mut();
    }
    let res = std::panic::catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: Pointer checked non-null and owned by caller during this call.
        let eng = unsafe { &*engine };
        let vm = {
            let Ok(g) = eng.inner.lock() else {
                return std::ptr::null_mut();
            };
            g.state.view_model()
        };
        into_c_json(&project_vm(&vm))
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
    fn c_abi_round_trip_loads_directory_dispatches_actions_and_exports_tokens(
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

        // Wait briefly for async directory enumeration callback.
        for _ in 0..30 {
            if hits.load(Ordering::SeqCst) >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }

        // SAFETY: Valid engine pointer and returned UTF-8 CString.
        let vm_str = unsafe {
            let vm_ptr = ft_engine_view_model_json(engine);
            assert!(!vm_ptr.is_null());
            let s = CStr::from_ptr(vm_ptr).to_str()?.to_owned();
            ft_string_free(vm_ptr);
            s
        };
        let vm_val: serde_json::Value = serde_json::from_str(&vm_str)?;
        assert_eq!(vm_val["left"]["visible_items"], 2);
        assert_eq!(vm_val["dark_mode"], true);

        // Dispatch theme toggle + density cycle + Ctrl+K command palette via C-ABI JSON.
        for cmd in [
            r#"{"type":"ToggleTheme"}"#,
            r#"{"type":"CycleDensity"}"#,
            r#"{"type":"OpenCommandPalette"}"#,
        ] {
            let c_cmd = CString::new(cmd)?;
            // SAFETY: Valid engine and C string pointers.
            assert!(unsafe { ft_engine_dispatch_json(engine, c_cmd.as_ptr()) });
        }

        // SAFETY: Valid engine pointer and returned UTF-8 CString.
        let vm_str2 = unsafe {
            let vm_ptr2 = ft_engine_view_model_json(engine);
            let s = CStr::from_ptr(vm_ptr2).to_str()?.to_owned();
            ft_string_free(vm_ptr2);
            s
        };
        let vm_val2: serde_json::Value = serde_json::from_str(&vm_str2)?;
        assert_eq!(vm_val2["dark_mode"], false);
        assert_eq!(vm_val2["density"], "Comfortable");
        assert!(vm_val2["command_palette"].is_object());

        // Verify semantic theme tokens export cleanly for both Dark and Light modes.
        let tok_ptr = ft_engine_theme_tokens_json(true);
        // SAFETY: Valid UTF-8 CString returned by `ft_engine_theme_tokens_json`.
        let tok_str = unsafe {
            let s = CStr::from_ptr(tok_ptr).to_str()?.to_owned();
            ft_string_free(tok_ptr);
            s
        };
        let tok_val: serde_json::Value = serde_json::from_str(&tok_str)?;
        assert_eq!(tok_val["dark"], true);
        assert_eq!(tok_val["toolbar_height"], 40.0);

        // SAFETY: Valid engine pointer freed exactly once.
        unsafe { ft_engine_free(engine) };
        Ok(())
    }
}
