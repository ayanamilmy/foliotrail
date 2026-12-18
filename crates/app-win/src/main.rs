//! FolioTrail Native Win32 Shell (`app-win`).
//!
//! Hard invariants (`AGENTS.md` v2, `DESIGN_SYSTEM.md`, `PARITY_MATRIX.md`):
//! - ZERO disk I/O, `std::fs`, or `Win32::Storage::FileSystem` calls on the UI thread.
//! - Only dispatches `Action`s to `core-state` / `core-vfs` and renders immutable `ViewModel`s.
//! - Windows 11 Mica Alt (`DWMSBT_TABBEDWINDOW`), rounded corners (`DWMWCP_ROUND`), automatic
//!   immersive dark/light sync, integrated titlebar tabs, and native Snap Layouts (`HTMAXBUTTON`).
//! - Explicit COM Apartment discipline: UI thread initializes `COINIT_APARTMENTTHREADED` (STA).
//! - Mouse side buttons trigger strictly on button-up (`WM_XBUTTONUP`); event-driven ~0% idle CPU/GPU.

#[cfg(windows)]
mod renderer;

#[cfg(not(windows))]
fn main() {
    tracing_subscriber::fmt::init();
    tracing::warn!("app-win requires Windows");
}

#[cfg(windows)]
fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    if let Err(err) = win_main::run() {
        tracing::error!(error = %err, "FolioTrail exited with error");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod win_main {
    use std::collections::HashMap;
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::{Duration, Instant};

    use app_win::i18n::UiLang;
    use app_win::layout::{
        compute_window_layout, hit_test, pane_content_height, pane_under_point, HitTarget,
        WindowLayout,
    };
    use core_index::SearchQuery;
    use core_model::{EntryKind, VfsPath};
    use core_ops::{ConflictPolicy, UndoJournal, WalEntry};
    use core_state::{
        Action, AppState, ClipboardMode, DragState, Effect, FocusTarget, MouseSideButton,
        PaletteHit, PaneId, PreviewSnippet, SidebarEntry, SidebarIcon, SidebarSection, TabId,
        ToastLevel, TransferJobSummary, ViewModel,
    };
    use core_vfs::{LocalVfs, VfsBackend};
    use core_watch::{ActiveDirWatch, DEFAULT_COALESCE_WINDOW};
    use thiserror::Error;
    use tokio::runtime::Runtime;
    use tokio_util::sync::CancellationToken;
    use tracing::{error, info};
    use ui_tokens::{ChromeMetrics, ThemeMode};
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{BOOL, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
    use windows::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_TABBEDWINDOW,
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND,
    };
    use windows::Win32::Graphics::Gdi::{
        InvalidateRect, ScreenToClient, UpdateWindow, ValidateRect,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::UI::Controls::{MARGINS, WM_MOUSELEAVE};
    use windows::Win32::UI::HiDpi::{
        GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::Input::Ime::{
        ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, ImmSetCompositionWindow,
        CFS_POINT, COMPOSITIONFORM, GCS_COMPSTR,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyState, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_BACK, VK_CONTROL, VK_DELETE,
        VK_DOWN, VK_END, VK_ESCAPE, VK_F2, VK_F5, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_OEM_5,
        VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetMessageW, GetWindowLongPtrW, GetWindowRect, IsZoomed, KillTimer, LoadCursorW,
        PostMessageW, PostQuitMessage, RegisterClassExW, SetTimer, SetWindowLongPtrW, SetWindowPos,
        ShowWindow, TranslateMessage, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT,
        GWLP_USERDATA, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT,
        HTMAXBUTTON, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, MSG, SWP_NOACTIVATE,
        SWP_NOZORDER, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW, WM_APP, WM_CHAR, WM_CREATE,
        WM_DESTROY, WM_DPICHANGED, WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION,
        WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
        WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCCALCSIZE, WM_NCCREATE, WM_NCHITTEST,
        WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_PAINT, WM_RBUTTONUP, WM_SIZE, WM_TIMER, WM_XBUTTONUP,
        WNDCLASSEXW, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
    };

    use crate::renderer::{D2DRenderer, RenderError};

    const WM_APP_VFS_EVENT: u32 = WM_APP + 1;
    const SMOKE_TIMER_ID: usize = 0x5011;
    const TOAST_TIMER_ID: usize = 0x5012;
    const XBUTTON1_ID: u16 = 1;
    const XBUTTON2_ID: u16 = 2;
    const CF_UNICODETEXT_ID: u32 = 13;

    fn wake_ui(hwnd_raw: isize) {
        if hwnd_raw != 0 {
            // SAFETY: `PostMessageW` is thread-safe and wakes the UI message pump cleanly.
            let _ = unsafe {
                PostMessageW(
                    HWND(hwnd_raw as *mut std::ffi::c_void),
                    WM_APP_VFS_EVENT,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }
    }

    #[derive(Debug, Error)]
    pub(crate) enum ShellError {
        #[error("Win32 error: {0}")]
        Win32(#[from] windows::core::Error),
        #[error("Renderer error: {0}")]
        Render(#[from] RenderError),
        #[error("Async runtime init error: {0}")]
        Runtime(#[from] std::io::Error),
    }

    /// RAII guard for COM STA initialization (`COINIT_APARTMENTTHREADED`) on the UI thread.
    struct ComStaGuard;

    impl ComStaGuard {
        fn init() -> Result<Self, ShellError> {
            // SAFETY: UI thread initializes COM as STA per AGENTS.md §5.
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
            Ok(Self)
        }
    }

    impl Drop for ComStaGuard {
        fn drop(&mut self) {
            // SAFETY: Balances `CoInitializeEx` on the same thread.
            unsafe { CoUninitialize() };
        }
    }

    struct AppController {
        hwnd: HWND,
        external_drag: Vec<VfsPath>,
        clipboard_seq: Option<u32>,
        state: AppState,
        renderer: Option<D2DRenderer>,
        runtime: Runtime,
        vfs: Arc<LocalVfs>,
        action_tx: mpsc::Sender<Action>,
        action_rx: mpsc::Receiver<Action>,
        in_flight: HashMap<(PaneId, TabId), CancellationToken>,
        folder_size_cancels: HashMap<(PaneId, TabId), CancellationToken>,
        search_cancel: Option<CancellationToken>,
        watchers: HashMap<PaneId, (VfsPath, tokio::sync::oneshot::Sender<()>)>,
        wal: Arc<Mutex<UndoJournal>>,
        queues: core_ops::queue::Queues,
        controls: HashMap<u64, core_ops::queue::Control>,
        next_job_id: u64,
        preview_cancel: CancellationToken,
        last_preview_path: Option<VfsPath>,
        hover: Option<HitTarget>,
        lang: UiLang,
        cached_vm: Option<ViewModel>,
        cached_layout: Option<(f32, f32, WindowLayout)>,
        last_hover_paint: Instant,
        tracking_mouse: bool,
        dragging_sidebar: bool,
        dragging_scrollbar: Option<PaneId>,
        smoke_exit_ms: Option<u32>,
    }

    fn record_operation(
        wal: &Mutex<UndoJournal>,
        entry: WalEntry,
        tx: &mpsc::Sender<Action>,
        raw: isize,
    ) -> bool {
        let res = wal
            .lock()
            .map_err(|_| core_ops::OpsError::Unsafe("journal locked".into()))
            .and_then(|mut j| j.try_record(entry));
        if let Err(e) = res {
            let _ = tx.send(Action::Refresh(PaneId::Left));
            let _ = tx.send(Action::Refresh(PaneId::Right));
            let _ = tx.send(Action::ShowToast {
                level: ToastLevel::Warning,
                text: format!("Operation completed. Undo unavailable. {e}"),
            });
            wake_ui(raw);
            return false;
        }
        true
    }

    impl AppController {
        fn new(
            left_start: VfsPath,
            right_start: VfsPath,
            smoke_exit_ms: Option<u32>,
        ) -> Result<(Self, Vec<Effect>), ShellError> {
            let runtime = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(4)
                .thread_name("foliotrail-io")
                .enable_all()
                .build()?;

            let (state, init_effects) =
                AppState::new(left_start, right_start, Some(os_win::compare_names_natural));
            let (action_tx, action_rx) = mpsc::channel();

            Ok((
                Self {
                    hwnd: HWND::default(),
                    external_drag: Vec::new(),
                    clipboard_seq: None,
                    state,
                    renderer: None,
                    runtime,
                    vfs: Arc::new(LocalVfs::new()),
                    action_tx,
                    action_rx,
                    in_flight: HashMap::new(),
                    folder_size_cancels: HashMap::new(),
                    search_cancel: None,
                    watchers: HashMap::new(),
                    wal: Arc::new(Mutex::new(UndoJournal::local())),
                    queues: Default::default(),
                    controls: HashMap::new(),
                    next_job_id: 1,
                    preview_cancel: CancellationToken::new(),
                    last_preview_path: None,
                    hover: None,
                    lang: UiLang::Zh,
                    cached_vm: None,
                    cached_layout: None,
                    last_hover_paint: Instant::now() - Duration::from_secs(1),
                    tracking_mouse: false,
                    dragging_sidebar: false,
                    dragging_scrollbar: None,
                    smoke_exit_ms,
                },
                init_effects,
            ))
        }

        fn alloc_job_id(&mut self) -> u64 {
            let id = self.next_job_id;
            self.next_job_id = self.next_job_id.saturating_add(1);
            id
        }

        fn sync_watchers(&mut self) {
            if self.hwnd.0.is_null() {
                return;
            }
            let panes = if self.state.dual_pane {
                vec![PaneId::Left, PaneId::Right]
            } else {
                vec![PaneId::Left]
            };
            self.watchers.retain(|pane, _| panes.contains(pane));

            for pane in panes {
                let Some(path) = self.state.pane(pane).active().map(|t| t.path.clone()) else {
                    continue;
                };
                if self.watchers.get(&pane).is_some_and(|(p, _)| p == &path) {
                    continue;
                }
                self.watchers.remove(&pane);
                if path.is_virtual() {
                    continue;
                }
                let tx = self.action_tx.clone();
                let hwnd_raw = self.hwnd.0 as isize;
                let (stop, closed) = tokio::sync::oneshot::channel();
                self.watchers.insert(pane, (path.clone(), stop));
                let handle = self.runtime.handle().clone();
                self.runtime.spawn(async move {
                    let ready = tokio::task::spawn_blocking(move || {
                        ActiveDirWatch::start(&path, DEFAULT_COALESCE_WINDOW, &handle, move |_| {
                            let _ = tx.send(Action::Refresh(pane));
                            wake_ui(hwnd_raw);
                        })
                    })
                    .await;
                    match ready {
                        Ok(Ok(watcher)) => {
                            let _ = closed.await;
                            let _ = tokio::task::spawn_blocking(move || drop(watcher)).await;
                        }
                        Ok(Err(e)) => error!(%e,"directory watcher unavailable"),
                        Err(e) => error!(%e,"directory watcher interrupted"),
                    }
                });
            }
        }

        fn sync_preview(&mut self) {
            if !self.state.preview_pane_open {
                self.preview_cancel.cancel();
                self.last_preview_path = None;
                return;
            }
            let target = self.state.focused_regular_file(self.state.active_pane);
            if target == self.last_preview_path {
                return;
            }
            self.preview_cancel.cancel();
            self.last_preview_path = target.clone();
            let Some(path) = target else {
                self.state.preview_snippet = None;
                return;
            };
            self.load_preview(path);
        }

        fn load_preview(&mut self, path: VfsPath) {
            self.preview_cancel.cancel();
            self.preview_cancel = CancellationToken::new();
            let cancel = self.preview_cancel.clone();
            let tx = self.action_tx.clone();
            let hwnd_raw = self.hwnd.0 as isize;
            self.runtime.spawn(async move {
                let ext = path
                    .file_name()
                    .rsplit('.')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let image = if matches!(
                    ext.as_str(),
                    "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
                ) {
                    match os_win::ipc::shell(
                        os_win::ipc::Request::Thumbnail {
                            path: path.to_platform_display(true).into(),
                            edge: 256,
                        },
                        cancel.clone(),
                    )
                    .await
                    {
                        Ok(os_win::ipc::Reply::Pixels {
                            width,
                            height,
                            bgra,
                        }) if width > 0
                            && height > 0
                            && width <= 256
                            && height <= 256
                            && bgra.len() == (width * height * 4) as usize =>
                        {
                            Some(core_state::PreviewBitmap {
                                width,
                                height,
                                bgra: bgra.into(),
                            })
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                if cancel.is_cancelled() {
                    return;
                }
                let text = if image.is_some() {
                    Some(String::new())
                } else {
                    let text = core_ops::read_text_preview(path.clone()).await;
                    if std::env::var_os("FOLIOTRAIL_PREVIEW_WASM").is_some() {
                        match os_win::ipc::shell(
                            os_win::ipc::Request::Annotate(path.to_platform_display(true).into()),
                            cancel.clone(),
                        )
                        .await
                        {
                            Ok(os_win::ipc::Reply::Annotation(value)) => {
                                Some(format!("Plugin  {value}\n{}", text.unwrap_or_default()))
                            }
                            _ => text,
                        }
                    } else {
                        text
                    }
                };
                if !cancel.is_cancelled() {
                    let _ = tx.send(Action::SetPreviewSnippet(text.map(|text| PreviewSnippet {
                        path,
                        text,
                        image,
                    })));
                    wake_ui(hwnd_raw);
                }
            });
        }

        fn schedule_toast_timer(&self) {
            if !self.hwnd.0.is_null() && self.state.toast.is_some() {
                // SAFETY: Starts/resets 3.5s auto-dismiss timer for non-blocking Toast capsule.
                let _ = unsafe { SetTimer(self.hwnd, TOAST_TIMER_ID, 3500, None) };
            }
        }

        fn spawn_sidebar_discovery(&self) {
            let vfs = Arc::clone(&self.vfs);
            let tx = self.action_tx.clone();
            let hwnd_raw = self.hwnd.0 as isize;

            self.runtime.spawn(async move {
                let mut entries = Vec::new();
                if let Ok(profile) = std::env::var("USERPROFILE") {
                    let home = VfsPath::from_raw(&profile);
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
                    label: "This PC".to_owned(),
                    path: VfsPath::volumes_root(),
                    icon: SidebarIcon::Drive,
                    online: true,
                    total_bytes: None,
                    free_bytes: None,
                });
                entries.push(SidebarEntry {
                    section: SidebarSection::CloudAndNetwork,
                    label: "WSL Linux".to_owned(),
                    path: VfsPath::from_raw("//wsl.localhost"),
                    icon: SidebarIcon::Wsl,
                    online: true,
                    total_bytes: None,
                    free_bytes: None,
                });

                if tx.send(Action::SetSidebarEntries(entries)).is_ok() && hwnd_raw != 0 {
                    // SAFETY: Thread-safe wake of the UI message loop.
                    let _ = unsafe {
                        PostMessageW(
                            HWND(hwnd_raw as *mut std::ffi::c_void),
                            WM_APP_VFS_EVENT,
                            WPARAM(0),
                            LPARAM(0),
                        )
                    };
                }
            });
        }

        fn invalidate_view_cache(&mut self) {
            self.cached_vm = None;
            self.cached_layout = None;
        }

        fn ensure_cached_view(&mut self) -> (&ViewModel, &WindowLayout) {
            let (w_dip, h_dip) = self.current_viewport_dips();
            if self.cached_vm.is_none() {
                self.cached_vm = Some(self.state.view_model());
                self.cached_layout = None;
            }
            let layout_stale = !matches!(
                self.cached_layout,
                Some((cw, ch, _)) if (cw - w_dip).abs() < 0.5 && (ch - h_dip).abs() < 0.5
            );
            if layout_stale {
                if let Some(vm) = &self.cached_vm {
                    self.cached_layout =
                        Some((w_dip, h_dip, compute_window_layout(w_dip, h_dip, vm)));
                }
            }
            let vm = self
                .cached_vm
                .get_or_insert_with(|| self.state.view_model());
            let (_, _, layout) = self
                .cached_layout
                .get_or_insert_with(|| (w_dip, h_dip, compute_window_layout(w_dip, h_dip, vm)));
            (vm, layout)
        }

        fn paint_now(&mut self) {
            if !self.hwnd.0.is_null() {
                // SAFETY: Marks client dirty and flushes `WM_PAINT` immediately so input never lags.
                unsafe {
                    let _ = InvalidateRect(self.hwnd, None, false);
                    let _ = UpdateWindow(self.hwnd);
                }
            }
        }

        fn dispatch_action(&mut self, action: Action) {
            self.invalidate_view_cache();
            let had_toast = self.state.toast.clone();
            let query_menu = matches!(action, Action::OpenContextMenu { row: Some(_), .. });
            let export = matches!(action, Action::CopySelection(_) | Action::CutSelection(_));
            let effects = self.state.dispatch(action);
            if export {
                if let Some(files) = &self.state.clipboard {
                    self.clipboard_seq = os_win::drop_files::export_files(self.hwnd, &files.paths);
                    if self.clipboard_seq.is_none() {
                        self.state.dispatch(Action::ShowToast {
                            level: ToastLevel::Error,
                            text: "System clipboard unavailable. Internal paste only.".into(),
                        });
                    }
                }
            }
            if query_menu {
                if let Some(path) = self.state.menu_path() {
                    let tx = self.action_tx.clone();
                    let hwnd_raw = self.hwnd.0 as isize;
                    self.runtime.spawn(async move {
                        if let Ok(os_win::ipc::Reply::Commands(entries)) = os_win::ipc::shell(
                            os_win::ipc::Request::Menu(path.to_platform_display(true).into()),
                            CancellationToken::new(),
                        )
                        .await
                        {
                            let _ = tx.send(Action::ShellCommands { path, entries });
                            wake_ui(hwnd_raw);
                        }
                    });
                }
            }
            self.run_effects(effects);
            self.sync_watchers();
            self.sync_preview();
            if self.state.toast != had_toast && self.state.toast.is_some() {
                self.schedule_toast_timer();
            }
        }

        fn run_effects(&mut self, effects: Vec<Effect>) {
            let mut needs_paint = false;

            for effect in effects {
                match effect {
                    Effect::LoadDirectory {
                        pane,
                        tab_id,
                        token,
                        path,
                    } => {
                        if let Some(prev) = self.in_flight.remove(&(pane, tab_id)) {
                            prev.cancel();
                        }
                        if let Some(prev_sz) = self.folder_size_cancels.remove(&(pane, tab_id)) {
                            prev_sz.cancel();
                        }
                        let cancel = CancellationToken::new();
                        let sz_cancel = CancellationToken::new();
                        self.in_flight.insert((pane, tab_id), cancel.clone());
                        self.folder_size_cancels
                            .insert((pane, tab_id), sz_cancel.clone());

                        let vfs = Arc::clone(&self.vfs);
                        let tx = self.action_tx.clone();
                        let hwnd_raw = self.hwnd.0 as isize;

                        self.runtime.spawn(async move {
                            let res = vfs.list_dir(&path, cancel).await;
                            let space = if res.is_ok() && !path.is_virtual() {
                                vfs.query_volume_space(&path).await
                            } else {
                                None
                            };
                            let msg = match res {
                                Ok(snapshot) => {
                                    let snap_arc = Arc::new(snapshot);
                                    // Launch non-blocking background folder-size aggregation (`VIEW-03`).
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
                                            let tx_sz = tx.clone();
                                            tokio::spawn(async move {
                                                core_index::aggregate_folder_sizes_async(
                                                    dir_for_sz.clone(),
                                                    folders,
                                                    sz_cancel,
                                                    move |folder_name, size_bytes| {
                                                        let _ = tx_sz.send(
                                                            Action::FolderSizeComputed {
                                                                pane,
                                                                tab_id,
                                                                dir_path: dir_for_sz.clone(),
                                                                folder_name,
                                                                size_bytes,
                                                            },
                                                        );
                                                        wake_ui(hwnd_raw);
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
                            if tx.send(msg).is_ok() && hwnd_raw != 0 {
                                // SAFETY: `PostMessageW` safely wakes UI thread.
                                let _ = unsafe {
                                    PostMessageW(
                                        HWND(hwnd_raw as *mut std::ffi::c_void),
                                        WM_APP_VFS_EVENT,
                                        WPARAM(0),
                                        LPARAM(0),
                                    )
                                };
                            }
                        });
                    }
                    Effect::CancelLoad { pane, tab_id } => {
                        if let Some(prev) = self.in_flight.remove(&(pane, tab_id)) {
                            prev.cancel();
                        }
                        if let Some(prev_sz) = self.folder_size_cancels.remove(&(pane, tab_id)) {
                            prev_sz.cancel();
                        }
                    }
                    Effect::OpenFile { path } => {
                        let vfs = Arc::clone(&self.vfs);
                        self.runtime.spawn(async move {
                            if let Err(err) = vfs.open_default(&path).await {
                                error!(%path, error = %err, "Failed to open file");
                            }
                        });
                    }
                    Effect::LaunchTerminal { shell, cwd } => {
                        let vfs = Arc::clone(&self.vfs);
                        self.runtime.spawn(async move {
                            if let Err(err) = vfs.launch_terminal(&shell, &cwd).await {
                                error!(%shell, %cwd, error = %err, "Failed to launch terminal");
                            }
                        });
                    }
                    Effect::RequestRename {
                        pane,
                        from,
                        new_name,
                    } => {
                        let vfs = Arc::clone(&self.vfs);
                        let wal = Arc::clone(&self.wal);
                        let tx = self.action_tx.clone();
                        let hwnd_raw = self.hwnd.0 as isize;
                        self.runtime.spawn(async move {
                            match vfs.rename(&from, &new_name).await {
                                Ok(to) => {
                                    if !record_operation(
                                        &wal,
                                        WalEntry::Rename {
                                            from: from.clone(),
                                            to: to.clone(),
                                        },
                                        &tx,
                                        hwnd_raw,
                                    ) {
                                        return;
                                    }
                                    let _ = tx.send(Action::Refresh(pane));
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Success,
                                        text: format!("Renamed to {}", to.file_name()),
                                    });
                                }
                                Err(err) => {
                                    error!(%from, %new_name, error = %err, "Rename failed");
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Warning,
                                        text: format!("Rename failed: {err}"),
                                    });
                                }
                            }
                            wake_ui(hwnd_raw);
                        });
                    }
                    Effect::CopyItems { sources, dest_dir } => {
                        let job_id = self.alloc_job_id();
                        let wal = Arc::clone(&self.wal);
                        let tx = self.action_tx.clone();
                        let hwnd_raw = self.hwnd.0 as isize;
                        let tx_prog = tx.clone();
                        let ctl = core_ops::queue::Control::default();
                        self.controls.insert(job_id, ctl.clone());
                        let queues = self.queues.clone();
                        let remote = sources
                            .iter()
                            .chain(std::iter::once(&dest_dir))
                            .any(|p| p.scheme() != core_model::VfsScheme::Local);
                        self.dispatch_action(Action::UpsertTransferJob(TransferJobSummary {
                            id: job_id,
                            title: "Queued".into(),
                            subtitle: dest_dir.file_name().to_owned(),
                            progress: 0.,
                            bytes_per_sec: 0,
                            paused: false,
                        }));
                        self.runtime.spawn(async move {
                            let Ok(_permit) = queues.admit(remote, &ctl).await else {
                                let _ = tx.send(Action::RemoveTransferJob(job_id));
                                wake_ui(hwnd_raw);
                                return;
                            };
                            let last = Mutex::new(None::<std::time::Instant>);
                            let checks = sources.clone();
                            let folder = dest_dir.clone();
                            let decision = tokio::task::spawn_blocking(move || {
                                if core_ops::batch_conflicts(&checks, &folder) {
                                    os_win::conflict_choice(&folder)
                                } else {
                                    Some(true)
                                }
                            })
                            .await;
                            let policy = match decision {
                                Ok(Some(true)) => ConflictPolicy::KeepBoth,
                                Ok(Some(false)) => ConflictPolicy::Skip,
                                _ => {
                                    let _ = tx.send(Action::RemoveTransferJob(job_id));
                                    wake_ui(hwnd_raw);
                                    return;
                                }
                            };
                            let journal = wal
                                .lock()
                                .map(|g| g.clone())
                                .map_err(|_| core_ops::OpsError::Unsafe("journal locked".into()));
                            let res = match journal {
                                Err(e) => Err(e),
                                Ok(j) => {
                                    j.transfer(
                                        job_id,
                                        sources,
                                        dest_dir,
                                        core_ops::TransferMode::Copy(policy),
                                        ctl.token(),
                                        move |prog| {
                                            ctl.checkpoint();
                                            if let Ok(mut sent) = last.lock() {
                                                if !prog.finished
                                                    && sent.is_some_and(|s| {
                                                        s.elapsed().as_millis() < 50
                                                    })
                                                {
                                                    return;
                                                }
                                                *sent = Some(std::time::Instant::now());
                                            }
                                            let _ = tx_prog.send(Action::UpsertTransferJob(
                                                TransferJobSummary {
                                                    id: prog.job_id,
                                                    title: prog.title,
                                                    subtitle: prog.subtitle,
                                                    progress: prog.progress,
                                                    bytes_per_sec: prog.bytes_per_sec,
                                                    paused: false,
                                                },
                                            ));
                                            wake_ui(hwnd_raw);
                                        },
                                    )
                                    .await
                                }
                            };
                            let _ = tx.send(Action::RemoveTransferJob(job_id));
                            match res {
                                Ok(n) => {
                                    let _ = tx.send(Action::Refresh(PaneId::Left));
                                    let _ = tx.send(Action::Refresh(PaneId::Right));
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Success,
                                        text: format!("Copied {n} item(s) — Ctrl+Z to undo"),
                                    });
                                }
                                Err(err) => {
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Error,
                                        text: format!("Copy failed: {err}"),
                                    });
                                }
                            }
                            wake_ui(hwnd_raw);
                        });
                    }
                    Effect::MoveItems { sources, dest_dir } => {
                        let job_id = self.alloc_job_id();
                        let wal = Arc::clone(&self.wal);
                        let tx = self.action_tx.clone();
                        let hwnd_raw = self.hwnd.0 as isize;
                        let tx_prog = tx.clone();
                        let ctl = core_ops::queue::Control::default();
                        self.controls.insert(job_id, ctl.clone());
                        let queues = self.queues.clone();
                        let remote = sources
                            .iter()
                            .chain(std::iter::once(&dest_dir))
                            .any(|p| p.scheme() != core_model::VfsScheme::Local);
                        self.dispatch_action(Action::UpsertTransferJob(TransferJobSummary {
                            id: job_id,
                            title: "Queued".into(),
                            subtitle: dest_dir.file_name().to_owned(),
                            progress: 0.,
                            bytes_per_sec: 0,
                            paused: false,
                        }));
                        self.runtime.spawn(async move {
                            let Ok(_permit) = queues.admit(remote, &ctl).await else {
                                let _ = tx.send(Action::RemoveTransferJob(job_id));
                                wake_ui(hwnd_raw);
                                return;
                            };
                            let last = Mutex::new(None::<std::time::Instant>);
                            let checks = sources.clone();
                            let folder = dest_dir.clone();
                            let decision = tokio::task::spawn_blocking(move || {
                                if core_ops::batch_conflicts(&checks, &folder) {
                                    os_win::conflict_choice(&folder)
                                } else {
                                    Some(true)
                                }
                            })
                            .await;
                            let policy = match decision {
                                Ok(Some(true)) => ConflictPolicy::KeepBoth,
                                Ok(Some(false)) => ConflictPolicy::Skip,
                                _ => {
                                    let _ = tx.send(Action::RemoveTransferJob(job_id));
                                    wake_ui(hwnd_raw);
                                    return;
                                }
                            };
                            let journal = wal
                                .lock()
                                .map(|g| g.clone())
                                .map_err(|_| core_ops::OpsError::Unsafe("journal locked".into()));
                            let res = match journal {
                                Err(e) => Err(e),
                                Ok(j) => {
                                    j.transfer(
                                        job_id,
                                        sources,
                                        dest_dir,
                                        core_ops::TransferMode::Move(policy),
                                        ctl.token(),
                                        move |prog| {
                                            ctl.checkpoint();
                                            if let Ok(mut sent) = last.lock() {
                                                if !prog.finished
                                                    && sent.is_some_and(|s| {
                                                        s.elapsed().as_millis() < 50
                                                    })
                                                {
                                                    return;
                                                }
                                                *sent = Some(std::time::Instant::now());
                                            }
                                            let _ = tx_prog.send(Action::UpsertTransferJob(
                                                TransferJobSummary {
                                                    id: prog.job_id,
                                                    title: prog.title,
                                                    subtitle: prog.subtitle,
                                                    progress: prog.progress,
                                                    bytes_per_sec: prog.bytes_per_sec,
                                                    paused: false,
                                                },
                                            ));
                                            wake_ui(hwnd_raw);
                                        },
                                    )
                                    .await
                                }
                            };
                            let _ = tx.send(Action::RemoveTransferJob(job_id));
                            match res {
                                Ok(n) => {
                                    let _ = tx.send(Action::Refresh(PaneId::Left));
                                    let _ = tx.send(Action::Refresh(PaneId::Right));
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Success,
                                        text: format!("Moved {n} item(s) — Ctrl+Z to undo"),
                                    });
                                }
                                Err(err) => {
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Warning,
                                        text: format!("Move failed: {err}"),
                                    });
                                }
                            }
                            wake_ui(hwnd_raw);
                        });
                    }
                    Effect::TrashItems { pane, paths } => {
                        let tx = self.action_tx.clone();
                        let hwnd_raw = self.hwnd.0 as isize;
                        self.runtime.spawn(async move {
                            match core_ops::trash_items(paths).await {
                                Ok(n) => {
                                    let _ = tx.send(Action::Refresh(pane));
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Success,
                                        text: format!("Moved {n} item(s) to Recycle Bin"),
                                    });
                                }
                                Err(err) => {
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Warning,
                                        text: format!("Trash failed: {err}"),
                                    });
                                }
                            }
                            wake_ui(hwnd_raw);
                        });
                    }
                    Effect::PermanentDeleteItems { pane, paths } => {
                        let tx = self.action_tx.clone();
                        let hwnd_raw = self.hwnd.0 as isize;
                        self.runtime.spawn(async move {
                            match core_ops::delete_permanent_items(paths).await {
                                Ok(n) => {
                                    let _ = tx.send(Action::Refresh(pane));
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Warning,
                                        text: format!("Permanently deleted {n} item(s)"),
                                    });
                                }
                                Err(err) => {
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Error,
                                        text: format!("Delete failed: {err}"),
                                    });
                                }
                            }
                            wake_ui(hwnd_raw);
                        });
                    }
                    Effect::CreateNewFolder { pane, parent } => {
                        let wal = Arc::clone(&self.wal);
                        let tx = self.action_tx.clone();
                        let hwnd_raw = self.hwnd.0 as isize;
                        self.runtime.spawn(async move {
                            match core_ops::create_unique_folder(
                                parent.clone(),
                                "New Folder".to_owned(),
                            )
                            .await
                            {
                                Ok(created) => {
                                    let name = created.file_name().to_owned();
                                    if !record_operation(
                                        &wal,
                                        WalEntry::CreateDir { path: created },
                                        &tx,
                                        hwnd_raw,
                                    ) {
                                        return;
                                    }
                                    let _ = tx.send(Action::Refresh(pane));
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Success,
                                        text: format!("Created folder \"{name}\""),
                                    });
                                }
                                Err(core_ops::OpsError::Os {
                                    code: 5 | 0x80070005,
                                    ..
                                }) => {
                                    let result = tokio::task::spawn_blocking(move || {
                                        os_win::elevation::request(
                                            &parent.to_platform_display(true),
                                        )
                                    })
                                    .await;
                                    let (level, text) = match result {
                                        Ok(Ok(())) => (
                                            ToastLevel::Success,
                                            "Created New Folder as administrator".to_owned(),
                                        ),
                                        Ok(Err(e)) => (ToastLevel::Error, e.to_string()),
                                        Err(e) => (ToastLevel::Error, e.to_string()),
                                    };
                                    let _ = tx.send(Action::Refresh(pane));
                                    let _ = tx.send(Action::ShowToast { level, text });
                                }
                                Err(err) => {
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Error,
                                        text: format!("New folder failed: {err}"),
                                    });
                                }
                            }
                            wake_ui(hwnd_raw);
                        });
                    }
                    Effect::UndoLastOp => {
                        let wal = Arc::clone(&self.wal);
                        let tx = self.action_tx.clone();
                        let hwnd_raw = self.hwnd.0 as isize;
                        self.runtime.spawn(async move {
                            let popped = wal
                                .lock()
                                .map_err(|_| core_ops::OpsError::Unsafe("journal locked".into()))
                                .and_then(|mut j| j.pop_undo());
                            match popped {
                                Ok(entry) => match core_ops::execute_wal_undo(entry).await {
                                    Ok(msg) => {
                                        let _ = tx.send(Action::Refresh(PaneId::Left));
                                        let _ = tx.send(Action::Refresh(PaneId::Right));
                                        let _ = tx.send(Action::ShowToast {
                                            level: ToastLevel::Success,
                                            text: msg,
                                        });
                                    }
                                    Err(err) => {
                                        let _ = tx.send(Action::ShowToast {
                                            level: ToastLevel::Warning,
                                            text: format!("Undo failed: {err}"),
                                        });
                                    }
                                },
                                Err(err) => {
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Warning,
                                        text: err.to_string(),
                                    });
                                }
                            }
                            wake_ui(hwnd_raw);
                        });
                    }
                    Effect::RedoLastOp => {
                        let wal = Arc::clone(&self.wal);
                        let tx = self.action_tx.clone();
                        let hwnd_raw = self.hwnd.0 as isize;
                        self.runtime.spawn(async move {
                            let popped = wal
                                .lock()
                                .map_err(|_| core_ops::OpsError::Unsafe("journal locked".into()))
                                .and_then(|mut j| j.pop_redo());
                            match popped {
                                Ok(entry) => match core_ops::execute_wal_redo(entry).await {
                                    Ok(msg) => {
                                        let _ = tx.send(Action::Refresh(PaneId::Left));
                                        let _ = tx.send(Action::Refresh(PaneId::Right));
                                        let _ = tx.send(Action::ShowToast {
                                            level: ToastLevel::Success,
                                            text: msg,
                                        });
                                    }
                                    Err(err) => {
                                        let _ = tx.send(Action::ShowToast {
                                            level: ToastLevel::Warning,
                                            text: format!("Redo failed: {err}"),
                                        });
                                    }
                                },
                                Err(err) => {
                                    let _ = tx.send(Action::ShowToast {
                                        level: ToastLevel::Warning,
                                        text: err.to_string(),
                                    });
                                }
                            }
                            wake_ui(hwnd_raw);
                        });
                    }
                    Effect::OpenProperties { path } => {
                        self.runtime.spawn(async move {
                            if let Err(err) = core_ops::open_properties(path).await {
                                error!(error = %err, "Failed to open properties dialog");
                            }
                        });
                    }
                    Effect::LoadPreviewText { path } => self.load_preview(path),
                    Effect::RunShellVerb { path, verb } => {
                        let tx = self.action_tx.clone();
                        let hwnd_raw = self.hwnd.0 as isize;
                        self.runtime.spawn(async move {
                            if !matches!(
                                os_win::ipc::shell(
                                    os_win::ipc::Request::Invoke {
                                        path: path.to_platform_display(true).into(),
                                        verb
                                    },
                                    CancellationToken::new()
                                )
                                .await,
                                Ok(os_win::ipc::Reply::Ok)
                            ) {
                                let _ = tx.send(Action::ShowToast {
                                    level: ToastLevel::Warning,
                                    text: "Shell command unavailable or timed out".into(),
                                });
                                wake_ui(hwnd_raw);
                            }
                        });
                    }
                    Effect::RunGlobalSearch { token, root, query } => {
                        if let Some(prev) = self.search_cancel.take() {
                            prev.cancel();
                        }
                        let cancel = CancellationToken::new();
                        self.search_cancel = Some(cancel.clone());
                        let tx = self.action_tx.clone();
                        let hwnd_raw = self.hwnd.0 as isize;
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
                                let _ = tx.send(Action::SetPaletteResults {
                                    token,
                                    backend_label: resp.backend.label().to_owned(),
                                    results,
                                });
                                wake_ui(hwnd_raw);
                            }
                        });
                    }
                    Effect::CopyPathToClipboard { path } => {
                        copy_text_to_clipboard(self.hwnd, &path.to_platform_display(true));
                        self.state.toast = Some(core_state::ToastMessage {
                            level: ToastLevel::Info,
                            text: format!("Copied path: {}", path.file_name()),
                        });
                        self.schedule_toast_timer();
                        needs_paint = true;
                    }
                    Effect::StartOleDrag { paths, .. } => {
                        self.external_drag = paths;
                    }
                    Effect::SyncNativeTheme(mode) => {
                        if !self.hwnd.0.is_null() {
                            apply_dwm_chrome(self.hwnd, mode);
                        }
                    }
                    Effect::InvalidateUi => {
                        needs_paint = true;
                    }
                }
            }

            if needs_paint && !self.hwnd.0.is_null() {
                // SAFETY: Marks client area dirty for on-demand `WM_PAINT`.
                let _ = unsafe { InvalidateRect(self.hwnd, None, false) };
            }
        }

        fn drain_async_actions(&mut self) {
            let mut batch = Vec::new();
            while let Ok(action) = self.action_rx.try_recv() {
                batch.push(action);
            }
            for action in batch {
                if let Action::RemoveTransferJob(id) = &action {
                    self.controls.remove(id);
                }
                self.dispatch_action(action);
            }
        }

        fn archive_selection(&mut self, pane: PaneId, extract: bool) {
            let sources = self.state.selected_paths(pane);
            let Some(first) = sources.first().cloned() else {
                return;
            };
            let Some(dir) = first.parent() else { return };
            if extract
                && (sources.len() != 1 || !VfsPath::is_supported_archive_name(first.file_name()))
            {
                self.dispatch_action(Action::ShowToast {
                    level: ToastLevel::Warning,
                    text: "Select a single ZIP, TAR or TGZ archive".into(),
                });
                return;
            }
            let id = self.alloc_job_id();
            let ctl = core_ops::queue::Control::default();
            self.controls.insert(id, ctl.clone());
            let queues = self.queues.clone();
            let wal = self.wal.clone();
            let tx = self.action_tx.clone();
            let raw = self.hwnd.0 as isize;
            self.dispatch_action(Action::UpsertTransferJob(TransferJobSummary {
                id,
                title: "Archive".into(),
                subtitle: first.file_name().into(),
                progress: 0.,
                bytes_per_sec: 0,
                paused: false,
            }));
            self.runtime.spawn(async move {
                let remote = dir.scheme() != core_model::VfsScheme::Local;
                let result = async {
                    let _permit = queues.admit(remote, &ctl).await?;
                    let token = ctl.token();
                    let updates = tx.clone();
                    let progress = move |p: core_ops::TransferProgress| {
                        ctl.checkpoint();
                        let _ = updates.send(Action::UpsertTransferJob(TransferJobSummary {
                            id,
                            title: p.title,
                            subtitle: p.subtitle,
                            progress: p.progress,
                            bytes_per_sec: p.bytes_per_sec,
                            paused: false,
                        }));
                        wake_ui(raw);
                    };
                    if extract {
                        let target = core_ops::create_unique_folder(
                            dir,
                            format!("{} extracted", first.file_name()),
                        )
                        .await?;
                        core_ops::extract_archive(
                            id,
                            first,
                            target.path().clone(),
                            token,
                            progress,
                        )
                        .await?;
                        Ok::<_, core_ops::OpsError>("Extracted into a new folder")
                    } else {
                        let target = dir.join(&format!("{}.zip", first.file_name()));
                        let created =
                            core_ops::compress_to_zip(id, sources, target, token, progress).await?;
                        wal.lock()
                            .map_err(|_| core_ops::OpsError::Unsafe("Journal locked".into()))?
                            .try_record(WalEntry::Copy {
                                created: vec![created],
                            })?;
                        Ok("ZIP created")
                    }
                }
                .await;
                let (level, text) = match result {
                    Ok(msg) => (ToastLevel::Success, msg.to_owned()),
                    Err(e) => (ToastLevel::Error, e.to_string()),
                };
                let _ = tx.send(Action::RemoveTransferJob(id));
                let _ = tx.send(Action::Refresh(pane));
                let _ = tx.send(Action::ShowToast { level, text });
                wake_ui(raw);
            });
        }

        fn target_pane(&self, x: f32, y: f32) -> Option<PaneId> {
            let (w, h) = self.current_viewport_dips();
            let layout = compute_window_layout(w, h, &self.state.view_model());
            std::iter::once(layout.left_pane)
                .chain(layout.right_pane)
                .find(|p| p.list_viewport.contains(x, y))
                .map(|p| p.pane)
        }

        fn dip_from_px(&self, x_px: f32, y_px: f32) -> (f32, f32) {
            let dpi = self.renderer.as_ref().map_or(96.0, D2DRenderer::dpi);
            let scale = (dpi / 96.0).max(1.0);
            (x_px / scale, y_px / scale)
        }

        fn current_viewport_dips(&self) -> (f32, f32) {
            self.renderer
                .as_ref()
                .map_or((1360.0, 840.0), D2DRenderer::viewport_dips)
        }

        fn scroll_from_track_y(&mut self, pane: PaneId, y_dip: f32) {
            let (w_dip, h_dip) = self.current_viewport_dips();
            let vm = self.state.view_model();
            let layout = compute_window_layout(w_dip, h_dip, &vm);
            let (pl, pvm) = match pane {
                PaneId::Left => (&layout.left_pane, &vm.left),
                PaneId::Right => {
                    if let (Some(rp), Some(rvm)) = (&layout.right_pane, &vm.right) {
                        (rp, rvm)
                    } else {
                        return;
                    }
                }
            };
            let content_h = pane_content_height(pl, pvm, &vm);
            let track_h = pl.scrollbar_track.height().max(1.0);
            let frac = ((y_dip - pl.scrollbar_track.top) / track_h).clamp(0.0, 1.0);
            let max_scroll = (content_h - pl.list_viewport.height()).max(0.0);
            self.dispatch_action(Action::ScrollTo {
                pane,
                offset_px: frac * max_scroll,
                viewport_height_px: pl.list_viewport.height(),
                content_height_px: content_h,
            });
        }

        fn position_ime_window(&self) {
            let Some(rename) = &self.state.inline_rename else {
                return;
            };
            let (w_dip, h_dip) = self.current_viewport_dips();
            let vm = self.state.view_model();
            let layout = compute_window_layout(w_dip, h_dip, &vm);
            let (pl, pvm) = match rename.pane {
                PaneId::Left => (&layout.left_pane, &vm.left),
                PaneId::Right => {
                    if let (Some(rp), Some(rvm)) = (&layout.right_pane, &vm.right) {
                        (rp, rvm)
                    } else {
                        return;
                    }
                }
            };
            let Some(row) = pvm.focus_row else {
                return;
            };
            let dpi = self.renderer.as_ref().map_or(96.0, D2DRenderer::dpi);
            let scale = dpi / 96.0;
            let row_h = vm.density.row_height();
            let x_dip = pl.list_viewport.left + 32.0 + (rename.cursor_char as f32 * 7.2);
            let y_dip = pl.list_viewport.top + (row as f32 * row_h) - pvm.scroll_offset_px;

            // SAFETY: `self.hwnd` is valid; `ImmReleaseContext` balances `ImmGetContext`.
            unsafe {
                let himc = ImmGetContext(self.hwnd);
                if !himc.is_invalid() {
                    let form = COMPOSITIONFORM {
                        dwStyle: CFS_POINT,
                        ptCurrentPos: POINT {
                            x: (x_dip * scale) as i32,
                            y: ((y_dip + row_h) * scale) as i32,
                        },
                        rcArea: RECT::default(),
                    };
                    let _ = ImmSetCompositionWindow(himc, &form);
                    let _ = ImmReleaseContext(self.hwnd, himc);
                }
            }
        }
    }

    fn apply_dwm_chrome(hwnd: HWND, mode: ThemeMode) {
        let dark = BOOL::from(mode == ThemeMode::Dark);
        let corner = DWMWCP_ROUND;
        let backdrop = DWMSBT_TABBEDWINDOW;
        let margins = MARGINS {
            cxLeftWidth: 1,
            cxRightWidth: 1,
            cyTopHeight: 1,
            cyBottomHeight: 1,
        };
        // SAFETY: Standard Win11 DWM attributes; silently ignored on older OS builds.
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                std::ptr::from_ref(&dark).cast(),
                std::mem::size_of::<BOOL>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                std::ptr::from_ref(&corner).cast(),
                std::mem::size_of_val(&corner) as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                std::ptr::from_ref(&backdrop).cast(),
                std::mem::size_of_val(&backdrop) as u32,
            );
            let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        }
    }

    fn copy_text_to_clipboard(hwnd: HWND, text: &str) {
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let byte_len = wide.len() * std::mem::size_of::<u16>();
        // SAFETY: Standard Win32 clipboard sequence owning global memory until transfer.
        unsafe {
            if OpenClipboard(hwnd).is_err() {
                return;
            }
            let _ = EmptyClipboard();
            if let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) {
                let ptr = GlobalLock(hmem);
                if !ptr.is_null() {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr.cast::<u16>(), wide.len());
                    let _ = GlobalUnlock(hmem);
                    let _ = SetClipboardData(CF_UNICODETEXT_ID, HANDLE(hmem.0));
                }
            }
            let _ = CloseClipboard();
        }
    }

    pub(crate) fn run() -> Result<(), ShellError> {
        let _com = ComStaGuard::init()?;
        // SAFETY: Enable Per-Monitor DPI Awareness v2 before creating any window.
        let _ =
            unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };

        let (left_start, right_start, smoke_exit_ms) = parse_cli_args();
        let (controller, init_effects) =
            AppController::new(left_start, right_start, smoke_exit_ms)?;
        let controller_ptr = Box::into_raw(Box::new(controller));

        // SAFETY: Retrieves current executable HINSTANCE.
        let hinstance = unsafe { GetModuleHandleW(None) }?;
        let class_name = w!("FolioTrailMainWindowV2");

        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinstance.into(),
            // SAFETY: Standard arrow cursor.
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }?,
            lpszClassName: class_name,
            ..Default::default()
        };

        // SAFETY: Valid window class registration.
        if unsafe { RegisterClassExW(&wc) } == 0 {
            // SAFETY: Reclaim box if class registration fails.
            let _ = unsafe { Box::from_raw(controller_ptr) };
            return Err(ShellError::Win32(windows::core::Error::from_win32()));
        }

        let title = HSTRING::from("FolioTrail");
        // SAFETY: `controller_ptr` is stored in `GWLP_USERDATA` inside `WM_NCCREATE`.
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_APPWINDOW,
                class_name,
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                1380,
                840,
                None,
                None,
                hinstance,
                Some(controller_ptr.cast()),
            )
        }?;

        // SAFETY: `controller_ptr` remains valid until after `GetMessageW` exits.
        unsafe {
            apply_dwm_chrome(hwnd, (*controller_ptr).state.theme);
            (*controller_ptr).spawn_sidebar_discovery();
            (*controller_ptr).run_effects(init_effects);
            (*controller_ptr).sync_watchers();
            if let Some(ms) = (*controller_ptr).smoke_exit_ms {
                let _ = SetTimer(hwnd, SMOKE_TIMER_ID, ms, None);
            }
            let _ = ShowWindow(hwnd, SW_SHOW);
        }

        let mut msg = MSG::default();
        // SAFETY: Blocking Win32 message loop -> ~0% idle CPU/GPU usage.
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // SAFETY: Window destroyed; reclaim controller cleanly.
        let _ = unsafe { Box::from_raw(controller_ptr) };
        Ok(())
    }

    fn parse_cli_args() -> (VfsPath, VfsPath, Option<u32>) {
        let mut positional = Vec::new();
        let mut smoke_exit_ms = None;
        let mut args = std::env::args().skip(1);

        while let Some(arg) = args.next() {
            if arg == "--smoke-exit-ms" {
                if let Some(val) = args.next() {
                    if let Ok(ms) = val.parse::<u32>() {
                        smoke_exit_ms = Some(ms);
                    }
                }
            } else {
                positional.push(arg);
            }
        }

        let default_dir = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("SystemDrive").map(|d| format!("{d}\\")))
            .unwrap_or_else(|_| "C:\\".to_owned());

        let left = positional
            .first()
            .map(|s| VfsPath::from_raw(s))
            .unwrap_or_else(|| VfsPath::from_raw(&default_dir));
        let right = positional
            .get(1)
            .map(|s| VfsPath::from_raw(s))
            .unwrap_or_else(VfsPath::volumes_root);

        (left, right, smoke_exit_ms)
    }

    fn sidebar_shortcut(ctrl: bool, shift: bool, vk: u16) -> bool {
        ctrl && !shift && vk == u16::from(b'B')
    }
    #[test]
    fn zip_chord_does_not_toggle_sidebar() {
        assert!(!sidebar_shortcut(true, true, 66));
        assert!(sidebar_shortcut(true, false, 66));
    }
    fn key_down(vk: u16) -> bool {
        // SAFETY: Synchronous modifier state query matching current input message.
        (unsafe { GetKeyState(i32::from(vk)) } & (1i16 << 15)) != 0
    }

    fn mouse_coords(lparam: LPARAM) -> (f32, f32) {
        let x = (lparam.0 & 0xFFFF) as i16 as f32;
        let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
        (x, y)
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            // SAFETY: `lparam` points to `CREATESTRUCTW`.
            let cs = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }

        // Remove standard non-client titlebar so our integrated 40px tab-titlebar fills edge-to-edge.
        if msg == WM_NCCALCSIZE && wparam.0 != 0 {
            return LRESULT(0);
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppController;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        // SAFETY: Pointer stays valid for the lifetime of the window.
        let ctrl = &mut *ptr;

        match msg {
            WM_CREATE => {
                ctrl.hwnd = hwnd;
                os_win::drop_files::enable(hwnd);
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                match D2DRenderer::new(
                    hwnd,
                    (rc.right - rc.left).max(1) as u32,
                    (rc.bottom - rc.top).max(1) as u32,
                    dpi,
                ) {
                    Ok(mut renderer) => {
                        renderer.set_lang(ctrl.lang);
                        ctrl.renderer = Some(renderer);
                    }
                    Err(err) => error!(error = %err, "Failed to initialize Direct2D renderer"),
                }
                LRESULT(0)
            }

            // Native border resize, caption drag, and Win11 Snap Layouts (`HTMAXBUTTON`)!
            WM_NCHITTEST => {
                let mut wr = RECT::default();
                let _ = GetWindowRect(hwnd, &mut wr);
                let sx = (lparam.0 & 0xFFFF) as i16 as i32;
                let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let border = 6i32;

                if !IsZoomed(hwnd).as_bool() {
                    let on_left = sx < wr.left + border;
                    let on_right = sx >= wr.right - border;
                    let on_top = sy < wr.top + border;
                    let on_bottom = sy >= wr.bottom - border;
                    if on_top && on_left {
                        return LRESULT(HTTOPLEFT as isize);
                    }
                    if on_top && on_right {
                        return LRESULT(HTTOPRIGHT as isize);
                    }
                    if on_bottom && on_left {
                        return LRESULT(HTBOTTOMLEFT as isize);
                    }
                    if on_bottom && on_right {
                        return LRESULT(HTBOTTOMRIGHT as isize);
                    }
                    if on_left {
                        return LRESULT(HTLEFT as isize);
                    }
                    if on_right {
                        return LRESULT(HTRIGHT as isize);
                    }
                    if on_top {
                        return LRESULT(HTTOP as isize);
                    }
                    if on_bottom {
                        return LRESULT(HTBOTTOM as isize);
                    }
                }

                let mut pt = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut pt);
                let (x, y) = ctrl.dip_from_px(pt.x as f32, pt.y as f32);

                // Fast-path: 95% of mouse events are below the 40px titlebar -> zero allocations!
                if y >= ChromeMetrics::TITLEBAR_HEIGHT {
                    return LRESULT(HTCLIENT as isize);
                }

                let (vm, layout) = ctrl.ensure_cached_view();
                match hit_test(layout, vm, x, y) {
                    Some(HitTarget::WinMaximize) => LRESULT(HTMAXBUTTON as isize),
                    Some(HitTarget::TitlebarDrag) => LRESULT(HTCAPTION as isize),
                    _ => LRESULT(HTCLIENT as isize),
                }
            }

            WM_NCLBUTTONDOWN if wparam.0 as u32 == HTMAXBUTTON => LRESULT(0),

            WM_NCLBUTTONUP if wparam.0 as u32 == HTMAXBUTTON => {
                let cmd = if IsZoomed(hwnd).as_bool() {
                    SW_RESTORE
                } else {
                    SW_MAXIMIZE
                };
                let _ = ShowWindow(hwnd, cmd);
                LRESULT(0)
            }

            WM_APP_VFS_EVENT => {
                ctrl.drain_async_actions();
                LRESULT(0)
            }

            WM_TIMER => {
                if wparam.0 == SMOKE_TIMER_ID {
                    let _ = KillTimer(hwnd, SMOKE_TIMER_ID);
                    let vm = ctrl.state.view_model();
                    info!(
                        left_items = vm.left.visible_items,
                        right_items = vm.right.as_ref().map_or(0, |r| r.visible_items),
                        sidebar_items = vm.sidebar_entries.len(),
                        "Smoke timer elapsed; closing cleanly"
                    );
                    let _ = DestroyWindow(hwnd);
                } else if wparam.0 == TOAST_TIMER_ID {
                    let _ = KillTimer(hwnd, TOAST_TIMER_ID);
                    ctrl.dispatch_action(Action::DismissToast);
                }
                LRESULT(0)
            }

            WM_SIZE => {
                let w = (lparam.0 & 0xFFFF) as u32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                if let Some(renderer) = &mut ctrl.renderer {
                    if let Err(err) = renderer.resize(w, h, dpi) {
                        error!(error = %err, "Renderer resize failed");
                    }
                }
                ctrl.cached_layout = None;
                let _ = InvalidateRect(hwnd, None, false);
                LRESULT(0)
            }

            WM_DPICHANGED => {
                let new_dpi = (wparam.0 & 0xFFFF) as f32;
                // SAFETY: `lparam` points to Windows suggested `RECT`.
                let suggested = &*(lparam.0 as *const RECT);
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    suggested.left,
                    suggested.top,
                    suggested.right - suggested.left,
                    suggested.bottom - suggested.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                let mut rc = RECT::default();
                let _ = GetClientRect(hwnd, &mut rc);
                if let Some(renderer) = &mut ctrl.renderer {
                    let _ = renderer.resize(
                        (rc.right - rc.left).max(1) as u32,
                        (rc.bottom - rc.top).max(1) as u32,
                        new_dpi.max(96.0),
                    );
                }
                ctrl.cached_layout = None;
                let _ = InvalidateRect(hwnd, None, false);
                LRESULT(0)
            }

            WM_PAINT => {
                let hover = ctrl.hover;
                let (w_dip, h_dip) = ctrl.current_viewport_dips();
                if ctrl.cached_vm.is_none() {
                    ctrl.cached_vm = Some(ctrl.state.view_model());
                    ctrl.cached_layout = None;
                }
                if let (Some(renderer), Some(vm)) = (&mut ctrl.renderer, &ctrl.cached_vm) {
                    match renderer.render(vm, hover) {
                        Ok(layout) => {
                            ctrl.cached_layout = Some((w_dip, h_dip, layout));
                        }
                        Err(err) => {
                            error!(error = %err, "Direct2D frame render failed");
                        }
                    }
                }
                let _ = ValidateRect(hwnd, None);
                LRESULT(0)
            }

            WM_MOUSEMOVE => {
                if !ctrl.tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    ctrl.tracking_mouse = true;
                }

                let (x_px, y_px) = mouse_coords(lparam);
                let (x, y) = ctrl.dip_from_px(x_px, y_px);

                if ctrl.dragging_sidebar {
                    ctrl.dispatch_action(Action::ResizeSidebar(x));
                    ctrl.paint_now();
                    return LRESULT(0);
                }
                if let Some(pane) = ctrl.dragging_scrollbar {
                    ctrl.scroll_from_track_y(pane, y);
                    ctrl.paint_now();
                    return LRESULT(0);
                }

                if !matches!(ctrl.state.drag, DragState::Idle) {
                    ctrl.dispatch_action(Action::PointerMove { x, y });
                }

                let next_hover = {
                    let (vm, layout) = ctrl.ensure_cached_view();
                    hit_test(layout, vm, x, y)
                };
                if next_hover != ctrl.hover {
                    ctrl.hover = next_hover;
                    let _ = InvalidateRect(hwnd, None, false);
                    // Paint immediately so mouse hover tracks the cursor with zero queue lag.
                    if ctrl.last_hover_paint.elapsed() >= Duration::from_millis(6) {
                        ctrl.last_hover_paint = Instant::now();
                        let _ = UpdateWindow(hwnd);
                    }
                }
                LRESULT(0)
            }

            WM_MOUSELEAVE => {
                ctrl.tracking_mouse = false;
                let external = std::mem::take(&mut ctrl.external_drag);
                if !external.is_empty()
                    && matches!(ctrl.state.drag, DragState::Active { .. })
                    && key_down(1)
                {
                    let tx = ctrl.action_tx.clone();
                    let raw = hwnd.0 as isize;
                    ctrl.runtime.spawn(async move {
                        use os_win::ipc::{Reply, Request};
                        let files = external
                            .iter()
                            .map(|p| p.to_platform_display(true).into())
                            .collect();
                        if !matches!(
                            os_win::ipc::shell(Request::DragCopy(files), CancellationToken::new())
                                .await,
                            Ok(Reply::Ok)
                        ) {
                            let _ = tx.send(Action::ShowToast {
                                level: ToastLevel::Warning,
                                text: "External drag unavailable or timed out. Try Ctrl+C.".into(),
                            });
                            wake_ui(raw);
                        }
                    });
                }
                ctrl.dispatch_action(Action::PointerUp);
                if ctrl.hover.take().is_some() {
                    let _ = InvalidateRect(hwnd, None, false);
                }
                LRESULT(0)
            }

            WM_LBUTTONDOWN => {
                let (x_px, y_px) = mouse_coords(lparam);
                let (x, y) = ctrl.dip_from_px(x_px, y_px);
                let (w_dip, h_dip) = ctrl.current_viewport_dips();
                let vm = ctrl.state.view_model();
                let layout = compute_window_layout(w_dip, h_dip, &vm);
                let active_pane = ctrl.state.active_pane;

                match hit_test(&layout, &vm, x, y) {
                    Some(HitTarget::PaletteHit { index }) => {
                        if let Some(pal) = &mut ctrl.state.command_palette {
                            pal.selected = index;
                        }
                        ctrl.dispatch_action(Action::CommitPaletteSelection);
                    }
                    Some(HitTarget::ContextMenuItem { command }) => {
                        ctrl.dispatch_action(Action::InvokeContextMenuCommand(command));
                    }
                    Some(HitTarget::WinMinimize) => {
                        let _ = ShowWindow(hwnd, SW_MINIMIZE);
                    }
                    Some(HitTarget::WinClose) => {
                        let _ = DestroyWindow(hwnd);
                    }
                    Some(HitTarget::TabChip { pane, tab_id }) => {
                        ctrl.dispatch_action(Action::SelectTab { pane, tab_id });
                    }
                    Some(HitTarget::TabClose { pane, tab_id }) => {
                        ctrl.dispatch_action(Action::CloseTab { pane, tab_id });
                    }
                    Some(HitTarget::NewTabButton { pane }) => {
                        let path = ctrl
                            .state
                            .pane(pane)
                            .active()
                            .map(|t| t.path.clone())
                            .unwrap_or_else(VfsPath::volumes_root);
                        ctrl.dispatch_action(Action::NewTab { pane, path });
                    }
                    Some(HitTarget::ToggleSidebar) => {
                        ctrl.dispatch_action(Action::ToggleSidebar);
                    }
                    Some(HitTarget::NavBack) => {
                        ctrl.dispatch_action(Action::GoBack(active_pane));
                    }
                    Some(HitTarget::NavForward) => {
                        ctrl.dispatch_action(Action::GoForward(active_pane));
                    }
                    Some(HitTarget::NavUp) => {
                        ctrl.dispatch_action(Action::GoUp(active_pane));
                    }
                    Some(HitTarget::NavRefreshOrStop) => {
                        ctrl.dispatch_action(Action::RefreshOrStop(active_pane));
                    }
                    Some(HitTarget::Breadcrumb { index }) => {
                        let target = vm
                            .active_pane_vm()
                            .breadcrumbs
                            .get(index)
                            .map(|(_, p)| p.clone());
                        if let Some(path) = target {
                            ctrl.dispatch_action(Action::Navigate {
                                pane: active_pane,
                                path,
                            });
                        }
                    }
                    Some(HitTarget::AddressBarEmpty) => {
                        ctrl.dispatch_action(Action::BeginAddressEdit(active_pane));
                    }
                    Some(HitTarget::SearchBox) => {
                        ctrl.dispatch_action(Action::FocusFilterInput(active_pane));
                    }
                    Some(HitTarget::SearchClear) => {
                        ctrl.dispatch_action(Action::SetFilterQuery {
                            pane: active_pane,
                            query: String::new(),
                        });
                    }
                    Some(HitTarget::ToggleViewMode) => {
                        ctrl.dispatch_action(Action::CycleViewMode);
                    }
                    Some(HitTarget::ToggleSplitPane) => {
                        ctrl.dispatch_action(Action::ToggleDualPane);
                    }
                    Some(HitTarget::TogglePreviewPane) => {
                        ctrl.dispatch_action(Action::TogglePreviewPane);
                    }
                    Some(HitTarget::ToggleLanguage) => {
                        ctrl.lang = ctrl.lang.toggle();
                        if let Some(renderer) = &mut ctrl.renderer {
                            renderer.set_lang(ctrl.lang);
                        }
                        ctrl.paint_now();
                    }
                    Some(HitTarget::ToggleTheme) => {
                        ctrl.dispatch_action(Action::ToggleTheme);
                    }
                    Some(HitTarget::SidebarSplitter) => {
                        ctrl.dragging_sidebar = true;
                    }
                    Some(HitTarget::SidebarItem { index }) => {
                        if let Some(entry) = vm.sidebar_entries.get(index) {
                            if entry.online {
                                ctrl.dispatch_action(Action::Navigate {
                                    pane: active_pane,
                                    path: entry.path.clone(),
                                });
                            }
                        }
                    }
                    Some(HitTarget::SortHeader { pane, key }) => {
                        ctrl.dispatch_action(Action::SetSort { pane, key });
                    }
                    Some(HitTarget::ScrollbarTrack { pane }) => {
                        ctrl.dragging_scrollbar = Some(pane);
                        ctrl.scroll_from_track_y(pane, y);
                    }
                    Some(HitTarget::FileRow { pane, row }) => {
                        ctrl.dispatch_action(Action::ClickRow {
                            pane,
                            row,
                            ctrl: key_down(VK_CONTROL.0),
                            shift: key_down(VK_SHIFT.0),
                        });
                        ctrl.dispatch_action(Action::PointerDown { pane, row, x, y });
                    }
                    Some(HitTarget::PaneEmpty { pane }) => {
                        ctrl.dispatch_action(Action::ActivatePane(pane));
                    }
                    Some(HitTarget::TransferPill) => {
                        ctrl.dispatch_action(Action::ToggleTransferDrawer);
                    }
                    Some(HitTarget::CycleDensity) => {
                        ctrl.dispatch_action(Action::CycleDensity);
                    }
                    _ => {
                        ctrl.dispatch_action(Action::DismissContextMenu);
                    }
                }
                let _ = UpdateWindow(hwnd);
                LRESULT(0)
            }

            WM_LBUTTONDBLCLK => {
                let (x_px, y_px) = mouse_coords(lparam);
                let (x, y) = ctrl.dip_from_px(x_px, y_px);
                let (w_dip, h_dip) = ctrl.current_viewport_dips();
                let vm = ctrl.state.view_model();
                let layout = compute_window_layout(w_dip, h_dip, &vm);

                if let Some(HitTarget::FileRow { pane, row }) = hit_test(&layout, &vm, x, y) {
                    ctrl.dispatch_action(Action::DoubleClickRow { pane, row });
                }
                LRESULT(0)
            }

            // Middle-click opens folder or sidebar entry in a new tab (Muscle-Memory #5).
            WM_MBUTTONUP => {
                let (x_px, y_px) = mouse_coords(lparam);
                let (x, y) = ctrl.dip_from_px(x_px, y_px);
                let (w_dip, h_dip) = ctrl.current_viewport_dips();
                let vm = ctrl.state.view_model();
                let layout = compute_window_layout(w_dip, h_dip, &vm);

                match hit_test(&layout, &vm, x, y) {
                    Some(HitTarget::FileRow { pane, row }) => {
                        ctrl.dispatch_action(Action::MiddleClickRow { pane, row });
                    }
                    Some(HitTarget::SidebarItem { index }) => {
                        if let Some(entry) = vm.sidebar_entries.get(index) {
                            if entry.online {
                                ctrl.dispatch_action(Action::NewTab {
                                    pane: ctrl.state.active_pane,
                                    path: entry.path.clone(),
                                });
                            }
                        }
                    }
                    Some(HitTarget::TabChip { pane, tab_id }) => {
                        ctrl.dispatch_action(Action::CloseTab { pane, tab_id });
                    }
                    _ => {}
                }
                LRESULT(0)
            }

            // Right-click opens flattened context menu (`SHL-01`) with instant synchronous paint.
            WM_RBUTTONUP => {
                let (x_px, y_px) = mouse_coords(lparam);
                let (x, y) = ctrl.dip_from_px(x_px, y_px);
                let hit = {
                    let (vm, layout) = ctrl.ensure_cached_view();
                    hit_test(layout, vm, x, y)
                };

                match hit {
                    Some(HitTarget::FileRow { pane, row }) => {
                        ctrl.dispatch_action(Action::OpenContextMenu {
                            x,
                            y,
                            pane,
                            row: Some(row),
                        });
                    }
                    Some(HitTarget::PaneEmpty { pane }) => {
                        ctrl.dispatch_action(Action::OpenContextMenu {
                            x,
                            y,
                            pane,
                            row: None,
                        });
                    }
                    _ => ctrl.dispatch_action(Action::DismissContextMenu),
                }
                let _ = UpdateWindow(hwnd);
                LRESULT(0)
            }

            windows::Win32::UI::WindowsAndMessaging::WM_DROPFILES => {
                if let Some((point, paths)) = os_win::drop_files::receive(wparam) {
                    let (x, y) = ctrl.dip_from_px(point.x as f32, point.y as f32);
                    if let Some(pane) = ctrl.target_pane(x, y) {
                        if let Some(destination) =
                            ctrl.state.pane(pane).active().map(|t| t.path.clone())
                        {
                            ctrl.dispatch_action(Action::ImportFiles {
                                pane,
                                destination,
                                paths,
                            });
                        }
                    }
                }
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                ctrl.external_drag.clear();
                let (x, y) = mouse_coords(lparam);
                let (x, y) = ctrl.dip_from_px(x, y);
                if let Some(pane) = ctrl.target_pane(x, y) {
                    ctrl.dispatch_action(Action::DropOnPane(pane));
                }
                ctrl.dragging_sidebar = false;
                ctrl.dragging_scrollbar = None;
                ctrl.dispatch_action(Action::PointerUp);
                LRESULT(0)
            }

            // Mouse side buttons trigger strictly on button-up per AGENTS.md & Muscle-Memory #5.
            WM_XBUTTONUP => {
                let xbutton = ((wparam.0 >> 16) & 0xFFFF) as u16;
                let pane = ctrl.state.active_pane;
                if xbutton == XBUTTON1_ID {
                    ctrl.dispatch_action(Action::MouseSideButtonUp {
                        pane,
                        button: MouseSideButton::Back,
                    });
                } else if xbutton == XBUTTON2_ID {
                    ctrl.dispatch_action(Action::MouseSideButtonUp {
                        pane,
                        button: MouseSideButton::Forward,
                    });
                }
                LRESULT(1)
            }

            WM_MOUSEWHEEL => {
                let wheel_delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                let mut pt = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let _ = ScreenToClient(hwnd, &mut pt);
                let (x, y) = ctrl.dip_from_px(pt.x as f32, pt.y as f32);
                let active_fallback = ctrl.state.active_pane;
                let (pane, step, viewport_h, content_h) = {
                    let (vm, layout) = ctrl.ensure_cached_view();
                    let pane = pane_under_point(layout, x, y).unwrap_or(active_fallback);
                    let (pl, pvm) = match pane {
                        PaneId::Left => (&layout.left_pane, &vm.left),
                        PaneId::Right => {
                            if let (Some(rp), Some(rvm)) = (&layout.right_pane, &vm.right) {
                                (rp, rvm)
                            } else {
                                (&layout.left_pane, &vm.left)
                            }
                        }
                    };
                    let content_h = pane_content_height(pl, pvm, vm);
                    let step = -(wheel_delta as f32 / 120.0) * (vm.density.row_height() * 3.0);
                    (pane, step, pl.list_viewport.height(), content_h)
                };
                ctrl.dispatch_action(Action::ScrollBy {
                    pane,
                    delta_px: step,
                    viewport_height_px: viewport_h,
                    content_height_px: content_h,
                });
                let _ = UpdateWindow(hwnd);
                LRESULT(0)
            }

            windows::Win32::UI::WindowsAndMessaging::WM_KILLFOCUS
                if ctrl.state.confirming_delete() =>
            {
                ctrl.dispatch_action(Action::DismissToast);
                LRESULT(0)
            }
            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                let ctrl_key = key_down(VK_CONTROL.0);
                let shift_key = key_down(VK_SHIFT.0);
                let alt_key = key_down(VK_MENU.0);
                let pane = ctrl.state.active_pane;

                if ctrl_key
                    && shift_key
                    && (vk == u16::from(b'P') || vk == u16::from(b'K'))
                    && lparam.0 & (1 << 30) == 0
                {
                    if let Some(job) = ctrl.state.transfer_jobs.first_mut() {
                        if let Some(ctl) = ctrl.controls.get(&job.id) {
                            if vk == u16::from(b'K') {
                                ctl.cancel()
                            } else {
                                job.paused = !job.paused;
                                ctl.pause(job.paused)
                            }
                            let _ = InvalidateRect(hwnd, None, false);
                        }
                    }
                    return LRESULT(0);
                }
                if ctrl.state.confirming_delete() && ![VK_CONTROL.0, VK_SHIFT.0].contains(&vk) {
                    if ctrl_key && shift_key && vk == VK_RETURN.0 && lparam.0 & (1 << 30) == 0 {
                        ctrl.dispatch_action(Action::ConfirmPermanentDelete(pane));
                    } else {
                        ctrl.dispatch_action(Action::DismissToast);
                    }
                    return LRESULT(0);
                }
                if matches!(ctrl.state.focus, FocusTarget::InlineRename(_)) {
                    if vk == VK_RETURN.0 {
                        ctrl.dispatch_action(Action::CommitInlineRename);
                    } else if vk == VK_ESCAPE.0 {
                        ctrl.dispatch_action(Action::CancelInlineRename);
                    } else if vk == VK_TAB.0 {
                        ctrl.dispatch_action(Action::ChainInlineRename {
                            forward: !shift_key,
                        });
                        ctrl.position_ime_window();
                    } else if vk == VK_BACK.0 {
                        ctrl.dispatch_action(Action::EditRename(None));
                    }
                    return LRESULT(0);
                }

                if matches!(ctrl.state.focus, FocusTarget::CommandPalette) {
                    if vk == VK_RETURN.0 {
                        ctrl.dispatch_action(Action::CommitPaletteSelection);
                    } else if vk == VK_ESCAPE.0 {
                        ctrl.dispatch_action(Action::DismissCommandPalette);
                    } else if vk == VK_UP.0 {
                        ctrl.dispatch_action(Action::MovePaletteSelection(-1));
                    } else if vk == VK_DOWN.0 {
                        ctrl.dispatch_action(Action::MovePaletteSelection(1));
                    } else if vk == VK_BACK.0 {
                        if let Some(p) = ctrl.state.command_palette.clone() {
                            let mut next = p.query;
                            next.pop();
                            ctrl.dispatch_action(Action::UpdatePaletteQuery(next));
                        }
                    }
                    return LRESULT(0);
                }

                if matches!(ctrl.state.focus, FocusTarget::AddressBar(_)) {
                    if vk == VK_RETURN.0 {
                        ctrl.dispatch_action(Action::CommitAddressEdit);
                    } else if vk == VK_ESCAPE.0 {
                        ctrl.dispatch_action(Action::CancelAddressEdit);
                    } else if vk == VK_BACK.0 {
                        if let Some(e) = ctrl.state.address_edit.clone() {
                            let mut next = e.text;
                            next.pop();
                            let cursor = next.chars().count();
                            ctrl.dispatch_action(Action::UpdateAddressText {
                                text: next,
                                cursor_char: cursor,
                            });
                        }
                    }
                    return LRESULT(0);
                }

                let (w_dip, h_dip) = ctrl.current_viewport_dips();
                let vm = ctrl.state.view_model();
                let layout = compute_window_layout(w_dip, h_dip, &vm);
                let viewport_h = layout.left_pane.list_viewport.height();
                let row_h = vm.density.row_height();

                if vk == VK_UP.0 && alt_key {
                    ctrl.dispatch_action(Action::GoUp(pane));
                } else if vk == VK_LEFT.0 && alt_key {
                    ctrl.dispatch_action(Action::GoBack(pane));
                } else if vk == VK_RIGHT.0 && alt_key {
                    ctrl.dispatch_action(Action::GoForward(pane));
                } else if alt_key && vk == u16::from(b'P') {
                    ctrl.dispatch_action(Action::TogglePreviewPane);
                } else if (ctrl_key && vk == u16::from(b'L')) || (alt_key && vk == u16::from(b'D'))
                {
                    ctrl.dispatch_action(Action::BeginAddressEdit(pane));
                } else if ctrl_key && vk == u16::from(b'K') {
                    let backend_label = core_index::detect_preferred_backend().label().to_owned();
                    ctrl.dispatch_action(Action::OpenCommandPalette { backend_label });
                } else if ctrl_key && vk == u16::from(b'F') {
                    ctrl.dispatch_action(Action::FocusFilterInput(pane));
                } else if sidebar_shortcut(ctrl_key, shift_key, vk) {
                    ctrl.dispatch_action(Action::ToggleSidebar);
                } else if ctrl_key && (vk == VK_OEM_5.0 || vk == u16::from(b'D')) {
                    ctrl.dispatch_action(Action::ToggleDualPane);
                } else if ctrl_key && shift_key && vk == u16::from(b'T') {
                    ctrl.dispatch_action(Action::ReopenClosedTab);
                } else if ctrl_key && vk == u16::from(b'T') {
                    let path = ctrl
                        .state
                        .pane(pane)
                        .active()
                        .map(|t| t.path.clone())
                        .unwrap_or_else(VfsPath::volumes_root);
                    ctrl.dispatch_action(Action::NewTab { pane, path });
                } else if ctrl_key && vk == u16::from(b'W') {
                    if let Some(tab_id) = ctrl.state.pane(pane).active().map(|t| t.id) {
                        ctrl.dispatch_action(Action::CloseTab { pane, tab_id });
                    }
                } else if ctrl_key && vk == u16::from(b'R') {
                    ctrl.dispatch_action(Action::RefreshOrStop(pane));
                } else if ctrl_key && shift_key && (vk == u16::from(b'B') || vk == u16::from(b'E'))
                {
                    if lparam.0 & (1 << 30) == 0 {
                        ctrl.archive_selection(pane, vk == u16::from(b'E'))
                    }
                } else if ctrl_key && shift_key && vk == u16::from(b'N') {
                    ctrl.dispatch_action(Action::CreateNewFolder(pane));
                } else if ctrl_key && shift_key && vk == u16::from(b'C') {
                    if let Some(p) = ctrl.state.focused_path(pane) {
                        ctrl.run_effects(vec![Effect::CopyPathToClipboard { path: p }]);
                    }
                } else if ctrl_key && vk == u16::from(b'C') {
                    ctrl.dispatch_action(Action::CopySelection(pane));
                } else if ctrl_key && vk == u16::from(b'X') {
                    ctrl.dispatch_action(Action::CutSelection(pane));
                } else if ctrl_key && vk == u16::from(b'V') {
                    if shift_key
                        || ctrl.state.clipboard.is_none()
                        || ctrl
                            .clipboard_seq
                            .is_some_and(|s| s != os_win::drop_files::sequence())
                    {
                        if let Some(destination) =
                            ctrl.state.pane(pane).active().map(|t| t.path.clone())
                        {
                            let tx = ctrl.action_tx.clone();
                            let raw = hwnd.0 as isize;
                            ctrl.runtime.spawn_blocking(move || {
                                let action = match os_win::drop_files::clipboard_files() {
                                    Some(paths) => Action::ImportFiles {
                                        pane,
                                        destination,
                                        paths,
                                    },
                                    None => Action::ShowToast {
                                        level: ToastLevel::Error,
                                        text: "No supported files in system clipboard".into(),
                                    },
                                };
                                let _ = tx.send(action);
                                wake_ui(raw);
                            });
                        }
                    } else {
                        ctrl.dispatch_action(Action::PasteIntoPane(pane));
                    }
                } else if ctrl_key && vk == u16::from(b'Z') {
                    ctrl.dispatch_action(Action::RequestUndo);
                } else if ctrl_key && vk == u16::from(b'Y') {
                    ctrl.dispatch_action(Action::RequestRedo);
                } else if ctrl_key && vk == u16::from(b'A') {
                    ctrl.dispatch_action(Action::SelectAll(pane));
                } else if ctrl_key && vk == u16::from(b'J') {
                    if lparam.0 & (1 << 30) == 0 {
                        let wal = Arc::clone(&ctrl.wal);
                        ctrl.runtime.spawn_blocking(move || {
                            let rows = wal
                                .lock()
                                .map_err(|_| "journal locked".to_owned())
                                .and_then(|journal| journal.recent().map_err(|e| e.to_string()))
                                .unwrap_or_else(|e| vec![e]);
                            os_win::ops::show_history(&rows);
                        });
                    }
                } else if ctrl_key && vk == u16::from(b'H') {
                    ctrl.dispatch_action(Action::ToggleShowHidden(pane));
                } else if vk == VK_DELETE.0 {
                    if shift_key {
                        ctrl.dispatch_action(Action::PermanentDeleteSelection(pane));
                    } else {
                        ctrl.dispatch_action(Action::TrashSelection(pane));
                    }
                } else if alt_key && vk == VK_RETURN.0 {
                    ctrl.dispatch_action(Action::OpenProperties(pane));
                } else if vk == VK_SPACE.0 && matches!(ctrl.state.focus, FocusTarget::FileList(_)) {
                    ctrl.dispatch_action(Action::ToggleQuickPreview);
                } else if vk == VK_UP.0 {
                    ctrl.dispatch_action(Action::MoveFocus {
                        pane,
                        delta: -1,
                        extend_selection: shift_key,
                    });
                    ctrl.dispatch_action(Action::EnsureFocusVisible {
                        pane,
                        viewport_height_px: viewport_h,
                        row_height_px: row_h,
                    });
                } else if vk == VK_DOWN.0 {
                    ctrl.dispatch_action(Action::MoveFocus {
                        pane,
                        delta: 1,
                        extend_selection: shift_key,
                    });
                    ctrl.dispatch_action(Action::EnsureFocusVisible {
                        pane,
                        viewport_height_px: viewport_h,
                        row_height_px: row_h,
                    });
                } else if vk == VK_PRIOR.0 {
                    let page = (viewport_h / row_h).max(1.0) as isize;
                    ctrl.dispatch_action(Action::MoveFocus {
                        pane,
                        delta: -page,
                        extend_selection: shift_key,
                    });
                    ctrl.dispatch_action(Action::EnsureFocusVisible {
                        pane,
                        viewport_height_px: viewport_h,
                        row_height_px: row_h,
                    });
                } else if vk == VK_NEXT.0 {
                    let page = (viewport_h / row_h).max(1.0) as isize;
                    ctrl.dispatch_action(Action::MoveFocus {
                        pane,
                        delta: page,
                        extend_selection: shift_key,
                    });
                    ctrl.dispatch_action(Action::EnsureFocusVisible {
                        pane,
                        viewport_height_px: viewport_h,
                        row_height_px: row_h,
                    });
                } else if vk == VK_HOME.0 {
                    ctrl.dispatch_action(Action::MoveFocus {
                        pane,
                        delta: isize::MIN / 2,
                        extend_selection: shift_key,
                    });
                    ctrl.dispatch_action(Action::EnsureFocusVisible {
                        pane,
                        viewport_height_px: viewport_h,
                        row_height_px: row_h,
                    });
                } else if vk == VK_END.0 {
                    ctrl.dispatch_action(Action::MoveFocus {
                        pane,
                        delta: isize::MAX / 2,
                        extend_selection: shift_key,
                    });
                    ctrl.dispatch_action(Action::EnsureFocusVisible {
                        pane,
                        viewport_height_px: viewport_h,
                        row_height_px: row_h,
                    });
                } else if vk == VK_RETURN.0 {
                    ctrl.dispatch_action(Action::ActivateFocusedRow(pane));
                } else if vk == VK_BACK.0 {
                    let has_filter = ctrl
                        .state
                        .pane(pane)
                        .active()
                        .is_some_and(|t| !t.filter.query.is_empty());
                    if has_filter || matches!(ctrl.state.focus, FocusTarget::FilterInput(_)) {
                        if let Some(tab) = ctrl.state.pane(pane).active() {
                            let mut q = tab.filter.query.clone();
                            q.pop();
                            ctrl.dispatch_action(Action::SetFilterQuery { pane, query: q });
                        }
                    } else {
                        ctrl.dispatch_action(Action::GoUp(pane));
                    }
                } else if vk == VK_TAB.0 && ctrl.state.dual_pane {
                    ctrl.dispatch_action(Action::ActivatePane(pane.other()));
                } else if vk == VK_F2.0 {
                    ctrl.dispatch_action(Action::StartInlineRename(pane));
                    ctrl.position_ime_window();
                } else if vk == VK_F5.0 {
                    ctrl.dispatch_action(Action::RefreshOrStop(pane));
                } else if vk == VK_ESCAPE.0 {
                    if ctrl.state.context_menu.is_some() {
                        ctrl.dispatch_action(Action::DismissContextMenu);
                    } else if ctrl
                        .state
                        .clipboard
                        .as_ref()
                        .is_some_and(|c| c.mode == ClipboardMode::Cut)
                    {
                        ctrl.dispatch_action(Action::ClearCutClipboard);
                    } else {
                        ctrl.dispatch_action(Action::SetFilterQuery {
                            pane,
                            query: String::new(),
                        });
                        ctrl.dispatch_action(Action::ActivatePane(pane));
                    }
                } else {
                    return DefWindowProcW(hwnd, msg, wparam, lparam);
                }
                LRESULT(0)
            }

            WM_CHAR => {
                if let Some(ch) = char::from_u32(wparam.0 as u32) {
                    if !ch.is_control() {
                        if ctrl.state.inline_rename.is_some() {
                            ctrl.dispatch_action(Action::EditRename(Some(ch)));
                            ctrl.position_ime_window();
                        } else if let Some(p) = ctrl.state.command_palette.clone() {
                            let mut next = p.query;
                            next.push(ch);
                            ctrl.dispatch_action(Action::UpdatePaletteQuery(next));
                        } else if let Some(e) = ctrl.state.address_edit.clone() {
                            let mut next = e.text;
                            next.push(ch);
                            let cursor = next.chars().count();
                            ctrl.dispatch_action(Action::UpdateAddressText {
                                text: next,
                                cursor_char: cursor,
                            });
                        } else if ch != ' '
                            || matches!(ctrl.state.focus, FocusTarget::FilterInput(_))
                        {
                            let pane = ctrl.state.active_pane;
                            if let Some(tab) = ctrl.state.pane(pane).active() {
                                let mut q = tab.filter.query.clone();
                                q.push(ch);
                                ctrl.dispatch_action(Action::SetFilterQuery { pane, query: q });
                            }
                        }
                    }
                }
                LRESULT(0)
            }

            WM_IME_STARTCOMPOSITION => {
                ctrl.position_ime_window();
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }

            WM_IME_COMPOSITION => {
                if (lparam.0 as u32 & GCS_COMPSTR.0) != 0 {
                    let himc = ImmGetContext(hwnd);
                    if !himc.is_invalid() {
                        let byte_len = ImmGetCompositionStringW(himc, GCS_COMPSTR, None, 0);
                        if byte_len > 0 {
                            let mut buf = vec![0u16; (byte_len as usize) / 2];
                            let _ = ImmGetCompositionStringW(
                                himc,
                                GCS_COMPSTR,
                                Some(buf.as_mut_ptr().cast()),
                                byte_len as u32,
                            );
                            ctrl.dispatch_action(Action::SetImeComposition(
                                String::from_utf16_lossy(&buf),
                            ));
                        }
                        let _ = ImmReleaseContext(hwnd, himc);
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }

            WM_IME_ENDCOMPOSITION => {
                ctrl.dispatch_action(Action::SetImeComposition(String::new()));
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }

            WM_DESTROY => {
                for ctl in ctrl.controls.values() {
                    ctl.cancel()
                }
                ctrl.watchers.clear();
                if let Some(tok) = ctrl.search_cancel.take() {
                    tok.cancel();
                }
                for (_, token) in ctrl.folder_size_cancels.drain() {
                    token.cancel();
                }
                for (_, token) in ctrl.in_flight.drain() {
                    token.cancel();
                }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                PostQuitMessage(0);
                LRESULT(0)
            }

            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}
