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
    use std::collections::{HashMap, HashSet};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{mpsc, Arc, Mutex};
    use std::time::{Duration, Instant};

    use app_win::assistant_layout::AssistantHit;
    use app_win::compare_layout::CompareHit;
    use app_win::history_layout::history_scroll_metrics;
    use app_win::i18n::{self, UiLang};
    use app_win::layout::{
        compute_window_layout, hit_test, pane_content_height, pane_under_point, HitTarget,
        WindowLayout,
    };
    use core_history::{
        BranchKind, ChangeKind, DiffSummary, GcPreview, HistoryError, HistoryStore, MergePlan,
        MergePolicy, RestorePlan, Snapshot, SnapshotId, SnapshotKind,
    };
    use core_index::SearchQuery;
    use core_model::{EntryKind, VfsPath};
    use core_ops::{consolidate, ConflictPolicy, OpsError, UndoJournal, WalEntry};
    use core_state::{
        Action, AppState, AssistantAction, AssistantBrowseFile, AssistantDialogInfo,
        AssistantDialogKind, AssistantEffect, AssistantTab, ClipboardMode, CompareAction,
        CompareCategory, CompareCounts, CompareEffect, ComparePlanConflictKind,
        ComparePlanConflictView, ComparePlanRenameView, ComparePlanView, CompareProgressStage,
        CompareResultView, CompareRowView, CompareSharedTarget, CompareUnknown, DragState, Effect,
        FocusTarget, HistoryBranchKind, HistoryBranchView, HistoryBusy, HistoryChangeCounts,
        HistoryDiffKind, HistoryDiffRow, HistoryFileRow, HistoryGcPlanView, HistoryGitCommitView,
        HistoryGitSummary, HistoryMergeChoice, HistoryMergePlanView, HistoryNoteKind,
        HistoryNoteView, HistoryOverview, HistoryRecoveryView, HistoryRestorePlanView,
        HistoryStalePreview, HistoryStorageView, MouseSideButton, PaletteHit, PaneId,
        PreviewBitmap, PreviewSnippet, SidebarEntry, SidebarIcon, SidebarSection, TabId,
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
    use windows::Win32::Foundation::{
        BOOL, FILETIME, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, RECT, SYSTEMTIME, WPARAM,
    };
    use windows::Win32::Graphics::Dwm::{
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMSBT_TABBEDWINDOW,
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND,
    };
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, InvalidateRect, MonitorFromWindow, ScreenToClient, UpdateWindow,
        ValidateRect, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable,
        OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};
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
        VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F2, VK_F5, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT,
        VK_OEM_5, VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetForegroundWindow, GetMessageW, GetWindowLongPtrW, GetWindowRect, IsIconic, IsZoomed,
        KillTimer, LoadCursorW, PostMessageW, PostQuitMessage, RegisterClassExW, SetTimer,
        SetWindowLongPtrW, SetWindowPos, ShowWindow, TranslateMessage, CS_DBLCLKS, CS_HREDRAW,
        CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA, HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION,
        HTCLIENT, HTLEFT, HTMAXBUTTON, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_ARROW, MSG,
        SWP_NOACTIVATE, SWP_NOZORDER, SW_HIDE, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, SW_SHOW,
        SW_SHOWNOACTIVATE, WM_APP, WM_CHAR, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_DPICHANGED,
        WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_KEYDOWN,
        WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
        WM_NCCALCSIZE, WM_NCCREATE, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_PAINT,
        WM_RBUTTONUP, WM_SIZE, WM_TIMER, WM_XBUTTONUP, WNDCLASSEXW, WS_EX_APPWINDOW,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_THICKFRAME,
    };

    use crate::renderer::{D2DRenderer, RenderError};

    const WM_APP_VFS_EVENT: u32 = WM_APP + 1;
    const SMOKE_TIMER_ID: usize = 0x5011;
    const TOAST_TIMER_ID: usize = 0x5012;
    const ASSISTANT_TIMER_ID: usize = 0x5013;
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
        #[error("Assistant did not render a frame")]
        AssistantFrameMissing,
        #[error("No completed comparison frame was presented")]
        CompareFrameMissing,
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

    struct HistorySession {
        origin_path: PathBuf,
        root_label: String,
        store: Arc<Mutex<HistoryStore>>,
    }

    enum HistoryEvent {
        Opened {
            generation: u64,
            origin_path: PathBuf,
            root_label: String,
            store: Arc<Mutex<HistoryStore>>,
        },
        Action {
            generation: u64,
            action: Action,
        },
    }

    struct OpenedHistory {
        store: Arc<Mutex<HistoryStore>>,
        overview: Option<HistoryOverview>,
        recovery: Option<core_history::RecoveryView>,
        root_label: String,
        origin_path: PathBuf,
    }

    fn lock_history(
        store: &Mutex<HistoryStore>,
    ) -> Result<std::sync::MutexGuard<'_, HistoryStore>, HistoryError> {
        store
            .lock()
            .map_err(|_| HistoryError::Invalid("history store lock was poisoned".into()))
    }

    fn display_root_label(path: &Path) -> String {
        let raw = path.to_string_lossy();
        raw.strip_prefix(r"\\?\").unwrap_or(&raw).to_owned()
    }

    fn compact_path_label(raw: &str, max_chars: usize) -> String {
        let normalized = raw.strip_prefix(r"\\?\").unwrap_or(raw);
        let count = normalized.chars().count();
        if count <= max_chars {
            return normalized.to_owned();
        }
        let keep = max_chars.saturating_sub(1);
        let mut out = String::from("…");
        out.extend(normalized.chars().skip(count.saturating_sub(keep)));
        out
    }

    fn history_change_counts(summary: DiffSummary) -> HistoryChangeCounts {
        HistoryChangeCounts {
            added: summary.added,
            removed: summary.removed,
            modified: summary.modified,
            renamed: summary.renamed,
            bytes_added: summary.bytes_added,
            bytes_removed: summary.bytes_removed,
        }
    }

    fn history_note_kind(kind: SnapshotKind) -> HistoryNoteKind {
        match kind {
            SnapshotKind::Initial => HistoryNoteKind::Initial,
            SnapshotKind::Change => HistoryNoteKind::Change,
            SnapshotKind::RestorePoint => HistoryNoteKind::RestorePoint,
            SnapshotKind::Restore => HistoryNoteKind::Restore,
            SnapshotKind::AutoRestorePoint => HistoryNoteKind::AutoRestorePoint,
            SnapshotKind::Merge => HistoryNoteKind::Merge,
        }
    }

    fn history_branch_kind(kind: BranchKind) -> HistoryBranchKind {
        match kind {
            BranchKind::Main => HistoryBranchKind::Main,
            BranchKind::Alternative => HistoryBranchKind::Alternative,
            BranchKind::Manual => HistoryBranchKind::Manual,
        }
    }

    fn history_diff_kind(kind: ChangeKind) -> HistoryDiffKind {
        match kind {
            ChangeKind::Added => HistoryDiffKind::Added,
            ChangeKind::Removed => HistoryDiffKind::Removed,
            ChangeKind::Modified => HistoryDiffKind::Modified,
            ChangeKind::Renamed => HistoryDiffKind::Renamed,
        }
    }

    fn history_diff_row(change: &core_history::Change) -> HistoryDiffRow {
        HistoryDiffRow {
            kind: Some(history_diff_kind(change.kind)),
            path: change.path.clone(),
            from_path: change.from_path.clone(),
            size_before: change.size_before,
            size_after: change.size_after,
            is_dir: change.is_dir,
        }
    }

    fn civil_days(year: i64, month: i64, day: i64) -> i64 {
        let y = year - i64::from(month <= 2);
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let mp = (month + 9) % 12;
        let doy = (153 * mp + 2) / 5 + day - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    fn local_system_time(timestamp_ms: i64) -> Option<SYSTEMTIME> {
        if timestamp_ms < -11_644_473_600_000 {
            return None;
        }
        let ticks = (timestamp_ms + 11_644_473_600_000).checked_mul(10_000)?;
        let utc = FILETIME {
            dwLowDateTime: (ticks & 0xFFFF_FFFF) as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut utc_st = SYSTEMTIME::default();
        // SAFETY: `utc` is a valid FILETIME and `utc_st` is a valid out pointer.
        if unsafe { FileTimeToSystemTime(&utc, &mut utc_st) }.is_err() {
            return None;
        }
        let mut local = SYSTEMTIME::default();
        // SAFETY: Both stack SYSTEMTIME values are valid; NULL selects the current time zone.
        if unsafe { SystemTimeToTzSpecificLocalTime(None, &utc_st, &mut local) }.is_err() {
            return None;
        }
        Some(local)
    }

    fn history_time_label(timestamp_ms: i64, lang: UiLang) -> String {
        let Some(st) = local_system_time(timestamp_ms) else {
            return format!("{}", timestamp_ms);
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|duration| i64::try_from(duration.as_millis()).ok())
            .unwrap_or_default();
        let Some(now) = local_system_time(now_ms) else {
            return format!("{}", timestamp_ms);
        };
        let days = civil_days(
            i64::from(now.wYear),
            i64::from(now.wMonth),
            i64::from(now.wDay),
        ) - civil_days(
            i64::from(st.wYear),
            i64::from(st.wMonth),
            i64::from(st.wDay),
        );
        let day_prefix = match lang {
            UiLang::Zh => match days {
                0 => "今天".to_owned(),
                1 => "昨天".to_owned(),
                _ if i64::from(st.wYear) == i64::from(now.wYear) => {
                    format!("{}月{}日", st.wMonth, st.wDay)
                }
                _ => format!("{}年{}月{}日", st.wYear, st.wMonth, st.wDay),
            },
            UiLang::En => {
                const MONTHS: [&str; 12] = [
                    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov",
                    "Dec",
                ];
                let month = MONTHS
                    .get(st.wMonth.saturating_sub(1) as usize)
                    .copied()
                    .unwrap_or("—");
                match days {
                    0 => "Today".to_owned(),
                    1 => "Yesterday".to_owned(),
                    _ if st.wYear == now.wYear => format!("{month} {}", st.wDay),
                    _ => format!("{month} {}, {}", st.wDay, st.wYear),
                }
            }
        };
        format!("{day_prefix} {:02}:{:02}", st.wHour, st.wMinute)
    }

    fn automatic_change_title(counts: HistoryChangeCounts, lang: UiLang) -> String {
        let only_renamed =
            counts.renamed > 0 && counts.added == 0 && counts.removed == 0 && counts.modified == 0;
        let only_added =
            counts.added > 0 && counts.renamed == 0 && counts.removed == 0 && counts.modified == 0;
        let only_removed =
            counts.removed > 0 && counts.renamed == 0 && counts.added == 0 && counts.modified == 0;
        let only_modified =
            counts.modified > 0 && counts.renamed == 0 && counts.added == 0 && counts.removed == 0;
        let total = counts.total();
        match (lang, only_renamed, only_added, only_removed, only_modified) {
            (UiLang::Zh, true, ..) => format!("移动或重命名了 {total} 个项目"),
            (UiLang::En, true, ..) => format!("Moved or renamed {total} items"),
            (UiLang::Zh, false, true, ..) => format!("新增了 {total} 个项目"),
            (UiLang::En, false, true, ..) => format!("Added {total} items"),
            (UiLang::Zh, false, false, true, _) => format!("移除了 {total} 个项目"),
            (UiLang::En, false, false, true, _) => format!("Removed {total} items"),
            (UiLang::Zh, false, false, false, true) => format!("修改了 {total} 个项目"),
            (UiLang::En, false, false, false, true) => format!("Changed {total} items"),
            (UiLang::Zh, ..) => format!("更新了 {total} 个项目"),
            (UiLang::En, ..) => format!("Updated {total} items"),
        }
    }

    fn snapshot_titles(snapshots: &[Snapshot], lang: UiLang) -> HashMap<u64, String> {
        let mut titles: HashMap<u64, String> = HashMap::new();
        for snapshot in snapshots {
            let title = if !snapshot.title.is_empty() {
                snapshot.title.clone()
            } else {
                match snapshot.kind {
                    SnapshotKind::Initial => match lang {
                        UiLang::Zh => "初始状态".into(),
                        UiLang::En => "Initial state".into(),
                    },
                    SnapshotKind::Change => {
                        automatic_change_title(history_change_counts(snapshot.stats), lang)
                    }
                    SnapshotKind::RestorePoint => match lang {
                        UiLang::Zh => "保存了此刻的文件".into(),
                        UiLang::En => "Saved this moment".into(),
                    },
                    SnapshotKind::AutoRestorePoint => match lang {
                        UiLang::Zh => "恢复前自动保存".into(),
                        UiLang::En => "Saved automatically".into(),
                    },
                    SnapshotKind::Restore => match lang {
                        UiLang::Zh => "回到了更早的时间点".into(),
                        UiLang::En => "Went back to an earlier moment".into(),
                    },
                    SnapshotKind::Merge => match lang {
                        UiLang::Zh => "合并了另一种方案".into(),
                        UiLang::En => "Merged another plan".into(),
                    },
                }
            };
            titles.insert(snapshot.id.0, title);
        }
        // Resolve restore titles after all ordinary titles exist.
        for snapshot in snapshots {
            if snapshot.kind == SnapshotKind::Restore && snapshot.title.is_empty() {
                let target = snapshot
                    .restored_from
                    .or_else(|| snapshot.parents.first().copied())
                    .and_then(|id| titles.get(&id.0).cloned());
                let resolved = match (lang, target) {
                    (UiLang::Zh, Some(target)) => format!("回到「{target}」"),
                    (UiLang::En, Some(target)) => format!("Went back to “{target}”"),
                    (UiLang::Zh, None) => "回到了更早的时间点".into(),
                    (UiLang::En, None) => "Went back to an earlier moment".into(),
                };
                titles.insert(snapshot.id.0, resolved);
            }
        }
        for snapshot in snapshots {
            if snapshot.pinned {
                if let Some(title) = titles.get_mut(&snapshot.id.0) {
                    title.push_str(match lang {
                        UiLang::Zh => " · 已固定",
                        UiLang::En => " · Pinned",
                    });
                }
            }
        }
        titles
    }

    fn snapshot_subtitle(snapshot: &Snapshot, lang: UiLang) -> String {
        match snapshot.kind {
            SnapshotKind::Initial => match lang {
                UiLang::Zh => "开始记录这个文件夹".into(),
                UiLang::En => "History started tracking this folder".into(),
            },
            SnapshotKind::Change => {
                let counts = history_change_counts(snapshot.stats);
                if counts.is_empty() {
                    match lang {
                        UiLang::Zh => "文件内容没有变化".into(),
                        UiLang::En => "No files changed".into(),
                    }
                } else {
                    i18n::history_change_summary(lang, &counts, true)
                }
            }
            SnapshotKind::RestorePoint => match lang {
                UiLang::Zh => "你手动收藏的还原点，随时可以回来".into(),
                UiLang::En => "A moment you chose to keep; come back any time".into(),
            },
            SnapshotKind::AutoRestorePoint => match lang {
                UiLang::Zh => "恢复前自动保存；你可以随时回到这里".into(),
                UiLang::En => "Auto-saved before restoring; you can always return here".into(),
            },
            SnapshotKind::Restore => match lang {
                UiLang::Zh => "恢复前的状态已自动保存，可随时撤销这次恢复".into(),
                UiLang::En => {
                    "The state before restoring was auto-saved; this restore can be undone".into()
                }
            },
            SnapshotKind::Merge => {
                let counts = history_change_counts(snapshot.stats);
                let changes = i18n::history_change_summary(lang, &counts, true);
                match (lang, changes.is_empty()) {
                    (UiLang::Zh, true) => "已保留两个方案；合并前的状态已自动保存".into(),
                    (UiLang::En, true) => {
                        "Both plans kept; the pre-merge state was auto-saved".into()
                    }
                    (UiLang::Zh, false) => format!("{changes}；合并前的状态已自动保存"),
                    (UiLang::En, false) => format!("{changes}; the pre-merge state was auto-saved"),
                }
            }
        }
    }

    fn build_history_overview_locked(
        store: &mut HistoryStore,
        lang: UiLang,
    ) -> Result<HistoryOverview, HistoryError> {
        store.ensure_initial()?;
        let _ = store.sync()?;
        overview_from_store(store, lang)
    }

    fn overview_from_store(
        store: &HistoryStore,
        lang: UiLang,
    ) -> Result<HistoryOverview, HistoryError> {
        let snapshots = store.list_snapshots()?;
        let branches = store.list_branches()?;
        let active = store
            .active_branch()?
            .ok_or_else(|| HistoryError::Invalid("no current plan".into()))?;
        let storage = store.storage_stats()?;
        let titles = snapshot_titles(&snapshots, lang);
        let mut notes: Vec<HistoryNoteView> = snapshots
            .iter()
            .map(|snapshot| HistoryNoteView {
                id: snapshot.id.0,
                parents: snapshot.parents.iter().map(|id| id.0).collect(),
                title: titles
                    .get(&snapshot.id.0)
                    .cloned()
                    .unwrap_or_else(|| snapshot.id.0.to_string()),
                subtitle: snapshot_subtitle(snapshot, lang),
                time_label: history_time_label(snapshot.created_ms, lang),
                created_ms: snapshot.created_ms,
                kind: history_note_kind(snapshot.kind),
                is_current: snapshot.id == active.tip,
                pinned: snapshot.pinned,
                restored_from: snapshot.restored_from.map(|id| id.0),
                auto_point: snapshot.auto_point.map(|id| id.0),
                merged_from: snapshot.merged_from.map(|id| id.0),
                counts: history_change_counts(snapshot.stats),
            })
            .collect();
        notes.sort_by_key(|note| std::cmp::Reverse((note.created_ms, note.id)));
        Ok(HistoryOverview {
            root_label: display_root_label(store.root()),
            current_branch: active.id.0,
            notes,
            branches: branches
                .into_iter()
                .map(|branch| HistoryBranchView {
                    id: branch.id.0,
                    name: branch.name,
                    kind: history_branch_kind(branch.kind),
                    tip: branch.tip.0,
                    created_ms: branch.created_ms,
                })
                .collect(),
            storage: HistoryStorageView {
                total_disk_bytes: storage.total_disk_bytes,
                content_bytes: storage.content_bytes,
                metadata_bytes: storage.metadata_bytes,
                logical_bytes: storage.logical_bytes,
                saved_bytes: storage.saved_bytes,
                snapshot_count: storage.snapshot_count,
                blob_count: storage.blob_count,
            },
        })
    }

    fn build_restore_plan_view(
        store: &HistoryStore,
        plan: &RestorePlan,
        lang: UiLang,
    ) -> Result<HistoryRestorePlanView, HistoryError> {
        let snapshots = store.list_snapshots()?;
        let titles = snapshot_titles(&snapshots, lang);
        Ok(HistoryRestorePlanView {
            plan_token: plan.plan_token.clone(),
            selected_paths: match &plan.scope {
                core_history::RestoreScope::WholeFolder => Vec::new(),
                core_history::RestoreScope::Selected(paths) => paths.clone(),
            },
            target: plan.target.0,
            target_title: titles
                .get(&plan.target.0)
                .cloned()
                .unwrap_or_else(|| "—".into()),
            target_time: history_time_label(plan.target_created_ms, lang),
            target_kind: history_note_kind(plan.target_kind),
            target_is_auto_point: plan.target_kind == SnapshotKind::AutoRestorePoint,
            rows: plan.changes.iter().map(history_diff_row).collect(),
            counts: history_change_counts(plan.summary),
            unchanged: plan.unchanged,
            target_file_count: plan.target_file_count,
            target_bytes: plan.target_bytes,
            required_bytes: plan.required_bytes,
            available_bytes: plan.available_bytes,
            unknown_paths: plan
                .unknown_paths
                .iter()
                .map(|issue| format!("{} — {}", issue.path, issue.reason))
                .collect(),
            backup_dir: compact_path_label(&plan.backup_dir, 58),
        })
    }

    fn build_merge_plan_view(
        store: &HistoryStore,
        plan: &MergePlan,
        lang: UiLang,
    ) -> Result<HistoryMergePlanView, HistoryError> {
        let snapshots = store.list_snapshots()?;
        let titles = snapshot_titles(&snapshots, lang);
        let mut conflict_paths: HashSet<String> = HashSet::new();
        let mut rows: Vec<HistoryDiffRow> = Vec::new();
        for conflict in &plan.conflicts {
            conflict_paths.insert(conflict.path.clone());
            rows.push(HistoryDiffRow {
                kind: Some(HistoryDiffKind::Modified),
                path: conflict.path.clone(),
                from_path: None,
                size_before: None,
                size_after: None,
                is_dir: false,
            });
        }
        for change in &plan.changes {
            if !conflict_paths.contains(&change.path) {
                rows.push(history_diff_row(change));
            }
        }
        Ok(HistoryMergePlanView {
            plan_token: plan.plan_token.clone(),
            other: plan.other.0,
            other_title: titles
                .get(&plan.other.0)
                .cloned()
                .unwrap_or_else(|| "—".into()),
            current_title: titles
                .get(&plan.current.0)
                .cloned()
                .unwrap_or_else(|| "—".into()),
            rows,
            counts: history_change_counts(plan.summary),
            conflicts: plan
                .conflicts
                .iter()
                .map(|conflict| conflict.path.clone())
                .collect(),
            is_noop: plan.is_noop,
        })
    }

    fn build_gc_plan_view(preview: GcPreview, forget_undo_links: bool) -> HistoryGcPlanView {
        HistoryGcPlanView {
            reclaimable_bytes: preview.reclaimable_bytes,
            snapshots: preview.obsolete_snapshots,
            trees: preview.obsolete_trees,
            blobs: preview.obsolete_blobs,
            cleared_undo_links: preview.cleared_undo_links,
            forget_undo_links,
        }
    }

    fn build_recovery_view(view: &core_history::RecoveryView) -> HistoryRecoveryView {
        HistoryRecoveryView {
            transaction_id: view.transaction_id.clone(),
            kind: view.kind.clone(),
            phase: view.phase.clone(),
            baseline_snapshot: view.baseline_snapshot,
            backup_dir: view.backup_dir.clone(),
            changes: view.changes.iter().map(history_diff_row).collect(),
            retained: view
                .retained
                .iter()
                .map(|item| format!("{}  ·  {}", item.state, item.path))
                .collect(),
            ambiguous: view.ambiguous.clone(),
            errors: view.errors.clone(),
        }
    }

    fn build_git_summary(
        repo: &mut core_git::Repository,
    ) -> Result<HistoryGitSummary, core_git::GitError> {
        let head = repo.head()?;
        let status = repo.status()?;
        let graph = repo.graph(5)?;
        Ok(HistoryGitSummary {
            branch: head.branch,
            head_short: head
                .oid
                .as_deref()
                .map(|id| id.chars().take(8).collect())
                .unwrap_or_default(),
            staged: status.staged.len(),
            unstaged: status.unstaged.len(),
            untracked: status.untracked.len(),
            conflicted: status.conflicted.len(),
            recent: graph
                .commits
                .into_iter()
                .take(3)
                .map(|commit| HistoryGitCommitView {
                    id_short: commit.id.chars().take(8).collect(),
                    summary: commit.summary,
                })
                .collect(),
        })
    }

    fn build_preview_action(preview: core_history::FolderPreview, token: u64) -> Action {
        let rows = preview
            .entries
            .into_iter()
            .map(|entry| HistoryFileRow {
                name: entry.name,
                path: entry.path,
                is_dir: entry.is_dir,
                size: entry.size,
                modified_ms: entry.modified_ms,
            })
            .collect();
        Action::HistoryPreviewLoaded {
            snapshot_id: preview.snapshot.0,
            folder: preview.folder,
            token,
            rows,
            total_files: preview.total_files,
            total_bytes: preview.total_bytes,
        }
    }

    fn compare_result_view(report: &consolidate::CompareReport) -> CompareResultView {
        CompareResultView {
            rows: report
                .entries
                .iter()
                .map(|entry| CompareRowView {
                    path: entry.path.clone(),
                    category: match entry.category {
                        consolidate::CompareCategory::SamePath => CompareCategory::Same,
                        consolidate::CompareCategory::Relocated => CompareCategory::Relocated,
                        consolidate::CompareCategory::Different => CompareCategory::Different,
                        consolidate::CompareCategory::Missing => CompareCategory::Missing,
                        consolidate::CompareCategory::Unknown => CompareCategory::Unknown,
                    },
                    target: entry.target.clone(),
                    other_matches: entry.other_matches.clone(),
                    other_match_count: entry.other_match_count,
                    unknown: entry.unknown.map(|reason| match reason {
                        consolidate::UnknownReason::SameIdentity => CompareUnknown::SameIdentity,
                        consolidate::UnknownReason::TargetNotFile => CompareUnknown::TargetNotFile,
                    }),
                    same_identity: entry.same_identity,
                })
                .collect(),
            counts: CompareCounts {
                total: report.counts.total,
                same: report.counts.same,
                relocated: report.counts.relocated,
                different: report.counts.different,
                missing: report.counts.missing,
                unknown: report.counts.unknown,
            },
            shared_targets: report
                .shared_targets
                .iter()
                .map(|shared| CompareSharedTarget {
                    target: shared.target.clone(),
                    sources: shared.sources.clone(),
                })
                .collect(),
        }
    }

    fn compare_plan_view(preview: &consolidate::PlanPreview, free: u64) -> ComparePlanView {
        let mut renamed = Vec::new();
        for output in &preview.outputs {
            if output.is_dir {
                continue;
            }
            for (index, relative) in &output.sources {
                if relative != &output.output {
                    renamed.push(ComparePlanRenameView {
                        source_root: preview
                            .plan
                            .sources
                            .get(*index)
                            .map(|inventory| inventory.root.clone())
                            .unwrap_or_default(),
                        source: relative.clone(),
                        output: output.output.clone(),
                    });
                }
            }
        }
        ComparePlanView {
            target: preview.plan.target.clone(),
            bytes: preview.plan.bytes,
            free_bytes: free,
            file_count: preview.file_count,
            dir_count: preview.dir_count,
            output_count: preview.outputs.len(),
            duplicate_outputs: preview
                .outputs
                .iter()
                .filter(|output| output.sources.len() > 1)
                .count(),
            conflicts: preview
                .conflicts
                .iter()
                .map(|conflict| ComparePlanConflictView {
                    kind: match conflict.kind {
                        consolidate::PlanConflictKind::Identical => {
                            ComparePlanConflictKind::Identical
                        }
                        consolidate::PlanConflictKind::Case => ComparePlanConflictKind::Case,
                        consolidate::PlanConflictKind::Different => {
                            ComparePlanConflictKind::Different
                        }
                    },
                    source: conflict.source.clone(),
                    output: conflict.output.clone(),
                })
                .collect(),
            renamed,
        }
    }

    fn assistant_dialog_info(info: os_win::dialog_assistant::DialogInfo) -> AssistantDialogInfo {
        AssistantDialogInfo {
            window_id: info.window_id,
            title: info.title,
            process_name: info.process_name,
            pid: info.pid,
            kind: match info.kind {
                os_win::dialog_assistant::DialogKind::Open => AssistantDialogKind::Open,
                os_win::dialog_assistant::DialogKind::SaveAs => AssistantDialogKind::SaveAs,
            },
        }
    }

    fn assistant_browse_files(
        listing: &os_win::dialog_assistant::DirListing,
    ) -> Vec<AssistantBrowseFile> {
        listing
            .files
            .iter()
            .map(|file| AssistantBrowseFile {
                path: file.path.clone(),
                name: file.name.clone(),
                size: file.size,
            })
            .collect()
    }

    fn read_clipboard_dib() -> Result<Vec<u8>, String> {
        struct ClipboardGuard;
        impl Drop for ClipboardGuard {
            fn drop(&mut self) {
                // SAFETY: matches the successful OpenClipboard call in read_clipboard_dib.
                unsafe {
                    let _ = CloseClipboard();
                }
            }
        }
        // SAFETY: read-only availability probe; the actual clipboard read happens only
        // inside this function, called from an explicit user click.
        let available = unsafe {
            IsClipboardFormatAvailable(17).is_ok() || IsClipboardFormatAvailable(8).is_ok()
        };
        if !available {
            return Err("The clipboard has no image (CF_DIB / CF_DIBV5).".into());
        }
        // SAFETY: the guard closes the clipboard on every return path below.
        unsafe { OpenClipboard(None) }
            .map_err(|error| format!("Could not open the clipboard: {error}"))?;
        let _guard = ClipboardGuard;
        let mut last = String::new();
        for format in [17u32, 8u32] {
            // SAFETY: the format is one of the DIB formats; the handle stays valid until
            // CloseClipboard and the guard is still alive here.
            let handle = match unsafe { GetClipboardData(format) } {
                Ok(handle) => handle,
                Err(error) => {
                    last = error.to_string();
                    continue;
                }
            };
            let global = HGLOBAL(handle.0);
            // SAFETY: global memory handle returned by GetClipboardData.
            let size = unsafe { GlobalSize(global) };
            if size == 0 || size > 64 * 1024 * 1024 {
                last = "clipboard image is empty or larger than 64 MiB".into();
                continue;
            }
            // SAFETY: GlobalLock returns a valid pointer for `size` bytes until GlobalUnlock.
            let pointer = unsafe { GlobalLock(global) };
            if pointer.is_null() {
                last = "clipboard memory is locked".into();
                continue;
            }
            // SAFETY: the clipboard block is at least `size` bytes and we copy before unlock.
            let bytes = unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), size) }.to_vec();
            // SAFETY: pairs with the GlobalLock above.
            let _ = unsafe { GlobalUnlock(global) };
            return Ok(bytes);
        }
        Err(if last.is_empty() {
            "Could not read an image from the clipboard.".into()
        } else {
            format!("Could not read an image from the clipboard: {last}")
        })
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
        history_tx: mpsc::Sender<HistoryEvent>,
        history_rx: mpsc::Receiver<HistoryEvent>,
        history_session: Option<HistorySession>,
        history_generation: u64,
        last_history_checkpoint: Instant,
        compare_cancels: HashMap<u64, Arc<AtomicBool>>,
        compare_plans: Arc<Mutex<HashMap<u64, consolidate::Plan>>>,
        assistant_drag_armed: bool,
        assistant_drag_paths: Vec<VfsPath>,
        assistant_hwnd: Option<HWND>,
        assistant_renderer: Option<D2DRenderer>,
        assistant_painted: bool,
        comparison_painted: bool,
        assistant_hover: Option<AssistantHit>,
        assistant_tracking_mouse: bool,
        assistant_visible: bool,
        assistant_anchor: u64,
        assistant_anchor_rect: Option<(i32, i32, i32, i32)>,
        image_pngs: Arc<Mutex<HashMap<u64, Arc<Vec<u8>>>>>,
        temp_pngs: Arc<Mutex<os_win::temp_files::TempPngStore>>,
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
            let (history_tx, history_rx) = mpsc::channel();
            let temp_pngs = Arc::new(Mutex::new(os_win::temp_files::TempPngStore::new(
                os_win::temp_files::default_root(),
            )));
            let cleanup_store = Arc::clone(&temp_pngs);
            runtime.spawn_blocking(move || {
                if let Ok(mut store) = cleanup_store.lock() {
                    let _ = store.cleanup_expired(
                        std::time::SystemTime::now(),
                        os_win::temp_files::DEFAULT_MAX_AGE,
                    );
                }
            });
            let image_pngs: Arc<Mutex<HashMap<u64, Arc<Vec<u8>>>>> =
                Arc::new(Mutex::new(HashMap::new()));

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
                    history_tx,
                    history_rx,
                    history_session: None,
                    history_generation: 0,
                    last_history_checkpoint: Instant::now() - Duration::from_secs(30),
                    compare_cancels: HashMap::new(),
                    compare_plans: Arc::new(Mutex::new(HashMap::new())),
                    assistant_drag_armed: false,
                    assistant_drag_paths: Vec::new(),
                    assistant_hwnd: None,
                    assistant_renderer: None,
                    assistant_painted: false,
                    comparison_painted: false,
                    assistant_hover: None,
                    assistant_tracking_mouse: false,
                    assistant_visible: false,
                    assistant_anchor: 0,
                    assistant_anchor_rect: None,
                    image_pngs,
                    temp_pngs,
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
            let maybe_checkpoint = matches!(
                &action,
                Action::Refresh(_)
                    | Action::RefreshOrStop(_)
                    | Action::ShowToast {
                        level: ToastLevel::Success,
                        ..
                    }
                    | Action::SnapshotLoaded { .. }
            );
            let list_dialogs = matches!(
                action,
                Action::Assistant(AssistantAction::SetEnabled(true) | AssistantAction::Open)
            );
            let image_changed = matches!(
                action,
                Action::Assistant(
                    AssistantAction::Close
                        | AssistantAction::Escape
                        | AssistantAction::DiscardImage
                        | AssistantAction::SetEnabled(false)
                        | AssistantAction::ImagePreviewReady { .. }
                        | AssistantAction::PasteImage
                        | AssistantAction::QuickImage
                )
            );
            let mut effects = self.state.dispatch(action);
            if image_changed {
                let current = self
                    .state
                    .dialog_assistant()
                    .image_preview
                    .as_ref()
                    .map(|p| p.token);
                if let Ok(mut images) = self.image_pngs.lock() {
                    images.retain(|token, _| Some(*token) == current);
                }
            }
            if list_dialogs
                && self.state.dialog_assistant().enabled
                && self.state.dialog_assistant_open()
            {
                effects.extend(
                    self.state
                        .dispatch(Action::Assistant(AssistantAction::EnumerateDialogs)),
                );
            }
            if !self.hwnd.0.is_null() {
                self.sync_assistant_window();
                self.invalidate_assistant_view();
            }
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
            if maybe_checkpoint {
                self.maybe_auto_checkpoint_history();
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
                    Effect::HistoryLoadOverview => self.begin_history_load(),
                    Effect::HistoryGitProbe => self.spawn_history_git_probe(),
                    Effect::HistoryGitStageAll => self.spawn_history_git_write(true),
                    Effect::HistoryGitUnstageAll => self.spawn_history_git_write(false),
                    Effect::HistoryLoadPreview {
                        snapshot_id,
                        folder,
                        token,
                    } => self.spawn_history_preview(snapshot_id, folder, token),
                    Effect::HistoryLoadCompare { token, from, to } => {
                        self.spawn_history_compare(token, from, to)
                    }
                    Effect::HistoryPlanRestore { target } => {
                        self.spawn_history_plan_restore(target)
                    }
                    Effect::HistoryPlanRestorePath { target, path } => {
                        self.spawn_history_plan_restore_path(target, path)
                    }
                    Effect::HistoryRestore { target, plan_token } => {
                        self.spawn_history_restore(target, plan_token)
                    }
                    Effect::HistorySaveAs { target } => self.spawn_history_save_as(target),
                    Effect::HistoryTogglePin {
                        snapshot_id,
                        pinned,
                    } => self.spawn_history_toggle_pin(snapshot_id, pinned),
                    Effect::HistoryCreateRestorePoint => self.spawn_history_create_point(),
                    Effect::HistoryPlanMerge { other } => self.spawn_history_plan_merge(other),
                    Effect::HistoryMerge {
                        other,
                        policy,
                        plan_token,
                    } => self.spawn_history_merge(other, policy, plan_token),
                    Effect::HistoryPlanGc { forget_undo_links } => {
                        self.spawn_history_plan_gc(forget_undo_links)
                    }
                    Effect::HistoryGc { forget_undo_links } => {
                        self.spawn_history_gc(forget_undo_links)
                    }
                    Effect::HistoryRetryRecovery => self.spawn_history_retry_recovery(),
                    Effect::HistoryAcceptRecovery => self.spawn_history_accept_recovery(),
                    Effect::HistoryExportRecovery => self.spawn_history_export_recovery(),
                    Effect::Compare(CompareEffect::Scan {
                        token,
                        source_root,
                        target_root,
                    }) => self.spawn_compare_scan(token, source_root, target_root),
                    Effect::Compare(CompareEffect::Plan {
                        token,
                        target,
                        roots,
                    }) => self.spawn_compare_plan(token, target, roots),
                    Effect::Compare(CompareEffect::Merge { token, plan_token }) => {
                        self.spawn_compare_merge(token, plan_token)
                    }
                    Effect::Compare(CompareEffect::Cancel { token }) => {
                        if let Some(flag) = self.compare_cancels.get(&token) {
                            flag.store(true, Ordering::SeqCst);
                        }
                        if let Ok(mut plans) = self.compare_plans.lock() {
                            plans.remove(&token);
                        }
                    }
                    Effect::Assistant(effect) => self.spawn_assistant_effect(effect),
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

        fn handle_assistant_toolbar(&mut self, hit: HitTarget) -> bool {
            if hit == HitTarget::ToggleAssistant {
                if self.state.dialog_assistant_open() {
                    self.dispatch_action(Action::Assistant(AssistantAction::Close));
                } else {
                    self.dispatch_action(Action::Assistant(AssistantAction::Open));
                }
                true
            } else {
                false
            }
        }

        /// Routes clicks that arrive on the assistant's own HWND through the shared pure
        /// state machine. The main window's hit-test never calls this anymore.
        fn handle_assistant_hit(&mut self, hit: AssistantHit) -> bool {
            let action = match hit {
                AssistantHit::Close => Some(AssistantAction::Close),
                AssistantHit::ToggleEnabled => Some(AssistantAction::SetEnabled(
                    !self.state.dialog_assistant().enabled,
                )),
                AssistantHit::Tab(tab) => Some(AssistantAction::SelectTab(tab)),
                AssistantHit::EnumerateDialogs => Some(AssistantAction::EnumerateDialogs),
                AssistantHit::DialogCandidate(index) => self
                    .state
                    .dialog_assistant()
                    .candidates
                    .get(index)
                    .map(|candidate| AssistantAction::SelectDialog {
                        window_id: candidate.window_id,
                    }),
                AssistantHit::Detach => Some(AssistantAction::Detach),
                AssistantHit::QuickImage => Some(AssistantAction::QuickImage),
                AssistantHit::JumpToPlace(index) => Some(AssistantAction::JumpToPlace(index)),
                AssistantHit::Place(index) => Some(AssistantAction::SelectPlace(index)),
                AssistantHit::LoadPlace => self
                    .state
                    .dialog_assistant()
                    .selected_place
                    .map(AssistantAction::LoadPlace),
                AssistantHit::NavigateSelectedPlace => Some(AssistantAction::NavigateSelectedPlace),
                AssistantHit::CopySelectedPlacePath => Some(AssistantAction::CopySelectedPlacePath),
                AssistantHit::LoadRecent => Some(AssistantAction::LoadRecent),
                AssistantHit::BrowseFile(index) => Some(AssistantAction::SelectBrowseFile(index)),
                AssistantHit::BrowsePrev => Some(AssistantAction::PageBrowse(-1)),
                AssistantHit::BrowseNext => Some(AssistantAction::PageBrowse(1)),
                AssistantHit::AddSelectedToStaging => Some(AssistantAction::AddSelectedToStaging),
                AssistantHit::Staged(index) => Some(AssistantAction::SelectStaged(index)),
                AssistantHit::RemoveStaged => self
                    .state
                    .dialog_assistant()
                    .selected_staged
                    .map(AssistantAction::RemoveStaged),
                AssistantHit::ClearStaged => Some(AssistantAction::ClearStaged),
                AssistantHit::RecheckStaged => Some(AssistantAction::RecheckStaged),
                AssistantHit::DragStaged => Some(AssistantAction::DragStaged),
                AssistantHit::FillSelectedStaged => Some(AssistantAction::FillSelectedStaged),
                AssistantHit::PasteImage => Some(AssistantAction::PasteImage),
                AssistantHit::GenerateTempPng => Some(AssistantAction::GenerateTempPng),
                AssistantHit::DragTempPng => Some(AssistantAction::DragTempPng),
                AssistantHit::UseTempPng => Some(AssistantAction::UseTempPng),
                AssistantHit::DiscardImage => Some(AssistantAction::DiscardImage),
            };
            if let Some(action) = action {
                self.dispatch_action(Action::Assistant(action));
            }
            true
        }

        fn handle_compare_hit(&mut self, hit: HitTarget) -> bool {
            match hit {
                HitTarget::ToggleCompare => {
                    if self.state.compare_open() {
                        self.dispatch_action(Action::Compare(CompareAction::Close));
                    } else {
                        self.dispatch_action(Action::Compare(CompareAction::Open));
                    }
                    true
                }
                HitTarget::Compare(hit) => {
                    let action = match hit {
                        CompareHit::Close => CompareAction::Close,
                        CompareHit::Swap => CompareAction::Swap,
                        CompareHit::Scan => CompareAction::StartScan,
                        CompareHit::CancelScan => CompareAction::CancelScan,
                        CompareHit::ToggleUnmatched => CompareAction::ToggleFilterUnmatched,
                        CompareHit::Category(category) => CompareAction::SelectCategory(category),
                        CompareHit::Row(index) => CompareAction::SelectRow(index),
                        CompareHit::PrevPage => CompareAction::Page(-1),
                        CompareHit::NextPage => CompareAction::Page(1),
                        CompareHit::LocateSource => {
                            CompareAction::Locate(core_state::CompareSide::Source)
                        }
                        CompareHit::LocateTarget => {
                            CompareAction::Locate(core_state::CompareSide::Target)
                        }
                        CompareHit::PlanStart => CompareAction::StartPlan,
                        CompareHit::CancelPlan => CompareAction::CancelPlan,
                        CompareHit::ConfirmMerge => CompareAction::ConfirmMerge,
                        CompareHit::CancelMerge => CompareAction::CancelMerge,
                    };
                    self.dispatch_action(Action::Compare(action));
                    true
                }
                _ => false,
            }
        }

        fn handle_history_hit(&mut self, hit: HitTarget) -> bool {
            match hit {
                HitTarget::ToggleHistory => {
                    if self.state.history_open() {
                        self.dispatch_action(Action::CloseHistory);
                    } else {
                        self.dispatch_action(Action::OpenHistory);
                    }
                    true
                }
                HitTarget::HistoryClose => {
                    self.dispatch_action(Action::CloseHistory);
                    true
                }
                HitTarget::HistoryCreatePoint => {
                    self.dispatch_action(Action::HistoryRequestCreatePoint);
                    true
                }
                HitTarget::HistoryRequestGc => {
                    self.dispatch_action(Action::HistoryRequestGc);
                    true
                }
                HitTarget::HistoryModeTab { mode } => {
                    self.dispatch_action(Action::SetHistoryMode(mode));
                    true
                }
                HitTarget::HistoryNote { snapshot_id } => {
                    self.dispatch_action(Action::HistorySelectNote(snapshot_id));
                    true
                }
                HitTarget::HistoryPreviewRow { index } => {
                    let picked = self.state.history().and_then(|ui| {
                        let target = ui.selected_note?;
                        let row = ui.preview_rows.get(index)?;
                        (!row.is_dir).then(|| (target, row.path.clone()))
                    });
                    if let Some((target, path)) = picked {
                        self.dispatch_action(Action::HistoryRequestRestorePath { target, path });
                    }
                    true
                }
                HitTarget::HistoryPreviewParent => {
                    self.dispatch_action(Action::HistoryPreviewParent);
                    true
                }
                HitTarget::HistoryCompareWithCurrent => {
                    self.dispatch_action(Action::HistoryCompareWithCurrent);
                    true
                }
                HitTarget::HistoryReturnNow => {
                    self.dispatch_action(Action::HistoryReturnToNow);
                    true
                }
                HitTarget::HistoryOpenGitActions => {
                    self.dispatch_action(Action::HistoryOpenGitActions);
                    true
                }
                HitTarget::HistoryGitStageAll => {
                    self.dispatch_action(Action::HistoryGitStageAll);
                    true
                }
                HitTarget::HistoryGitUnstageAll => {
                    self.dispatch_action(Action::HistoryGitUnstageAll);
                    true
                }
                HitTarget::HistoryGraphZoomOut => {
                    self.dispatch_action(Action::HistoryGraphZoom { delta: -0.15 });
                    true
                }
                HitTarget::HistoryGraphZoomIn => {
                    self.dispatch_action(Action::HistoryGraphZoom { delta: 0.15 });
                    true
                }
                HitTarget::HistoryGraphFit => {
                    self.dispatch_action(Action::HistoryGraphFit);
                    true
                }
                HitTarget::HistoryGraphFold => {
                    self.dispatch_action(Action::HistoryGraphToggleFold);
                    true
                }
                HitTarget::HistoryGraphLocateCurrent => {
                    self.dispatch_action(Action::HistoryGraphLocateCurrent);
                    true
                }
                HitTarget::HistoryTutorialOpen => {
                    self.dispatch_action(Action::HistoryTutorialStart);
                    true
                }
                HitTarget::HistoryTutorialAdvance => {
                    self.dispatch_action(Action::HistoryTutorialAdvance);
                    true
                }
                HitTarget::HistoryTutorialBack => {
                    self.dispatch_action(Action::HistoryTutorialBack);
                    true
                }
                HitTarget::HistoryTutorialReset => {
                    self.dispatch_action(Action::HistoryTutorialReset);
                    true
                }
                HitTarget::HistoryTutorialExit => {
                    self.dispatch_action(Action::HistoryTutorialExit);
                    true
                }
                HitTarget::HistoryRestore { target } => {
                    self.dispatch_action(Action::HistoryRequestRestore { target });
                    true
                }
                HitTarget::HistoryTogglePin { snapshot_id } => {
                    self.dispatch_action(Action::HistoryTogglePin { snapshot_id });
                    true
                }
                HitTarget::HistoryUndo { target } => {
                    self.dispatch_action(Action::HistoryRequestUndo { target });
                    true
                }
                HitTarget::HistoryMerge { other } => {
                    self.dispatch_action(Action::HistoryRequestMerge { other });
                    true
                }
                HitTarget::HistoryCompareStep { side, delta } => {
                    self.dispatch_action(Action::HistoryCompareStep { side, delta });
                    true
                }
                HitTarget::HistoryCompareSwap => {
                    self.dispatch_action(Action::HistoryCompareSwap);
                    true
                }
                HitTarget::HistoryCancelDialog => {
                    self.dispatch_action(Action::HistoryCancelDialog);
                    true
                }
                HitTarget::HistoryConfirmRestore => {
                    self.dispatch_action(Action::HistoryConfirmRestore);
                    true
                }
                HitTarget::HistorySaveAs => {
                    self.dispatch_action(Action::HistorySaveAs);
                    true
                }
                HitTarget::HistoryConfirmMerge { policy } => {
                    self.dispatch_action(Action::HistoryConfirmMerge { policy });
                    true
                }
                HitTarget::HistoryConfirmGc => {
                    self.dispatch_action(Action::HistoryConfirmGc);
                    true
                }
                HitTarget::HistoryToggleGcForgetLinks => {
                    self.dispatch_action(Action::HistoryToggleGcForgetLinks);
                    true
                }
                HitTarget::HistoryConfirmDialogAlt => {
                    self.dispatch_action(Action::HistoryConfirmMerge {
                        policy: HistoryMergeChoice::TakeOther,
                    });
                    true
                }
                HitTarget::HistoryRecoveryRetry => {
                    self.dispatch_action(Action::HistoryRecoveryRetry);
                    true
                }
                HitTarget::HistoryRecoveryAccept => {
                    self.dispatch_action(Action::HistoryRecoveryAccept);
                    true
                }
                HitTarget::HistoryRecoveryExport => {
                    self.dispatch_action(Action::HistoryRecoveryExport);
                    true
                }
                _ => false,
            }
        }

        fn history_handle(&self) -> Option<(u64, Arc<Mutex<HistoryStore>>)> {
            self.history_session
                .as_ref()
                .map(|session| (self.history_generation, Arc::clone(&session.store)))
        }

        fn begin_history_load(&mut self) {
            let Some(tab) = self.state.pane(self.state.active_pane).active() else {
                return;
            };
            let vfs_path = tab.path.clone();
            if vfs_path.is_virtual() || vfs_path.is_archive() {
                let _ = self.action_tx.send(Action::HistoryLoadFailed(
                    "File history is available for folders, not virtual or archive views".into(),
                ));
                wake_ui(self.hwnd.0 as isize);
                return;
            }
            let origin_path = PathBuf::from(vfs_path.to_platform_display(true));
            self.history_generation = self.history_generation.wrapping_add(1);
            let generation = self.history_generation;
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            let lang = self.lang;
            let reusable = self
                .history_session
                .as_ref()
                .filter(|session| session.origin_path == origin_path)
                .map(|session| (Arc::clone(&session.store), session.root_label.clone()));
            if let Some((store, root_label)) = reusable {
                self.runtime.spawn_blocking(move || {
                    let result = lock_history(&store).and_then(|mut guard| {
                        if let Some(view) = guard.pending_recovery()? {
                            return Ok(Action::HistoryRecoveryViewLoaded(Box::new(
                                build_recovery_view(&view),
                            )));
                        }
                        let mut overview = build_history_overview_locked(&mut guard, lang)?;
                        overview.root_label = root_label;
                        Ok(Action::HistoryOverviewLoaded(Box::new(overview)))
                    });
                    let action =
                        result.unwrap_or_else(|err| Action::HistoryLoadFailed(err.to_string()));
                    let _ = tx.send(HistoryEvent::Action { generation, action });
                    wake_ui(raw);
                });
                return;
            }
            self.history_session = None;
            self.runtime.spawn_blocking(move || {
                let requested_path = origin_path.clone();
                let result = (|| -> Result<OpenedHistory, HistoryError> {
                    let mut store = HistoryStore::open_default(&origin_path)?;
                    let recovery = store.pending_recovery()?;
                    let overview = if recovery.is_some() {
                        None
                    } else {
                        Some(build_history_overview_locked(&mut store, lang)?)
                    };
                    let root_label = display_root_label(store.root());
                    Ok(OpenedHistory {
                        store: Arc::new(Mutex::new(store)),
                        overview,
                        recovery,
                        root_label,
                        origin_path: requested_path,
                    })
                })();
                match result {
                    Ok(mut opened) => {
                        let root_label = opened.root_label.clone();
                        let recovery = opened.recovery.take();
                        let _ = tx.send(HistoryEvent::Opened {
                            generation,
                            origin_path: opened.origin_path.clone(),
                            root_label: opened.root_label.clone(),
                            store: Arc::clone(&opened.store),
                        });
                        let action = if let Some(view) = recovery {
                            Action::HistoryRecoveryViewLoaded(Box::new(build_recovery_view(&view)))
                        } else if let Some(mut overview) = opened.overview.take() {
                            overview.root_label = root_label;
                            Action::HistoryOverviewLoaded(Box::new(overview))
                        } else {
                            Action::HistoryLoadFailed("history loader returned no state".into())
                        };
                        let _ = tx.send(HistoryEvent::Action { generation, action });
                    }
                    Err(err) => {
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryLoadFailed(err.to_string()),
                        });
                    }
                }
                wake_ui(raw);
            });
        }

        fn spawn_history_git_probe(&mut self) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            self.runtime.spawn_blocking(move || {
                let root = match lock_history(&store) {
                    Ok(guard) => guard.root().to_path_buf(),
                    Err(err) => {
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryGitProbeFinished {
                                summary: None,
                                error: Some(err.to_string()),
                            },
                        });
                        wake_ui(raw);
                        return;
                    }
                };
                let result: Result<Option<HistoryGitSummary>, String> =
                    match core_git::Repository::discover(&root) {
                        Ok(mut repo) => build_git_summary(&mut repo)
                            .map(Some)
                            .map_err(|err| err.to_string()),
                        Err(core_git::GitError::NotRepository(_)) => Ok(None),
                        Err(err) => Err(err.to_string()),
                    };
                let action = match result {
                    Ok(summary) => Action::HistoryGitProbeFinished {
                        summary: summary.map(Box::new),
                        error: None,
                    },
                    Err(error) => Action::HistoryGitProbeFinished {
                        summary: None,
                        error: Some(error),
                    },
                };
                let _ = tx.send(HistoryEvent::Action { generation, action });
                wake_ui(raw);
            });
        }

        fn spawn_history_git_write(&mut self, stage_all: bool) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            self.runtime.spawn_blocking(move || {
                let root = match lock_history(&store) {
                    Ok(guard) => guard.root().to_path_buf(),
                    Err(err) => {
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOperationFinished {
                                level: ToastLevel::Error,
                                message: format!("Git update failed: {err}"),
                            },
                        });
                        wake_ui(raw);
                        return;
                    }
                };
                let result = (|| -> Result<HistoryGitSummary, String> {
                    let mut repo =
                        core_git::Repository::discover(&root).map_err(|err| err.to_string())?;
                    if stage_all {
                        repo.stage_all().map_err(|err| err.to_string())?;
                    } else {
                        repo.unstage_all().map_err(|err| err.to_string())?;
                    }
                    build_git_summary(&mut repo).map_err(|err| err.to_string())
                })();
                match result {
                    Ok(summary) => {
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryGitProbeFinished {
                                summary: Some(Box::new(summary)),
                                error: None,
                            },
                        });
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOperationFinished {
                                level: ToastLevel::Success,
                                message: if stage_all {
                                    "Git changes staged".into()
                                } else {
                                    "Git staged changes unstaged".into()
                                },
                            },
                        });
                    }
                    Err(error) => {
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOperationFinished {
                                level: ToastLevel::Error,
                                message: format!("Git update failed: {error}"),
                            },
                        });
                    }
                }
                wake_ui(raw);
            });
        }

        fn drain_history_events(&mut self) {
            let mut events = Vec::new();
            while let Ok(event) = self.history_rx.try_recv() {
                events.push(event);
            }
            for event in events {
                match event {
                    HistoryEvent::Opened {
                        generation,
                        origin_path,
                        root_label,
                        store,
                    } if generation == self.history_generation => {
                        self.history_session = Some(HistorySession {
                            origin_path,
                            root_label,
                            store,
                        });
                    }
                    HistoryEvent::Action { generation, action }
                        if generation == self.history_generation =>
                    {
                        self.dispatch_action(action);
                    }
                    _ => {}
                }
            }
        }

        fn spawn_history_preview(&mut self, snapshot_id: u64, folder: String, token: u64) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<Action, HistoryError> {
                    let guard = lock_history(&store)?;
                    let preview = guard.folder(SnapshotId(snapshot_id), &folder)?;
                    Ok(build_preview_action(preview, token))
                })();
                let action = result.unwrap_or_else(|err| Action::HistoryPreviewFailed {
                    token,
                    message: err.to_string(),
                });
                let _ = tx.send(HistoryEvent::Action { generation, action });
                wake_ui(raw);
            });
        }

        fn spawn_history_compare(&mut self, token: u64, from: u64, to: u64) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<Action, HistoryError> {
                    let guard = lock_history(&store)?;
                    let (changes, summary) = guard.diff(SnapshotId(from), SnapshotId(to))?;
                    Ok(Action::HistoryCompareLoaded {
                        token,
                        from,
                        to,
                        rows: changes.iter().map(history_diff_row).collect(),
                        counts: history_change_counts(summary),
                    })
                })();
                let action = result.unwrap_or_else(|err| Action::HistoryCompareFailed {
                    token,
                    message: err.to_string(),
                });
                let _ = tx.send(HistoryEvent::Action { generation, action });
                wake_ui(raw);
            });
        }

        fn spawn_history_plan_restore(&mut self, target: u64) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            let lang = self.lang;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<Action, HistoryError> {
                    let mut guard = lock_history(&store)?;
                    let plan = guard.plan_restore(SnapshotId(target))?;
                    let view = build_restore_plan_view(&guard, &plan, lang)?;
                    Ok(Action::HistoryRestorePlanReady(Box::new(view)))
                })();
                let action = result.unwrap_or_else(|err| Action::HistoryOperationFinished {
                    level: ToastLevel::Error,
                    message: format!("History restore failed: {err}"),
                });
                let _ = tx.send(HistoryEvent::Action { generation, action });
                wake_ui(raw);
            });
        }

        fn spawn_history_plan_restore_path(&mut self, target: u64, path: String) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            let lang = self.lang;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<Action, HistoryError> {
                    let mut guard = lock_history(&store)?;
                    let plan = guard.plan_restore_selected(SnapshotId(target), &[path])?;
                    let view = build_restore_plan_view(&guard, &plan, lang)?;
                    Ok(Action::HistoryRestorePlanReady(Box::new(view)))
                })();
                let action = result.unwrap_or_else(|err| Action::HistoryOperationFinished {
                    level: ToastLevel::Error,
                    message: format!("History restore failed: {err}"),
                });
                let _ = tx.send(HistoryEvent::Action { generation, action });
                wake_ui(raw);
            });
        }

        fn spawn_history_restore(&mut self, target: u64, plan_token: String) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            let lang = self.lang;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<(), HistoryError> {
                    let mut guard = lock_history(&store)?;
                    match guard.execute_restore_plan(&plan_token) {
                        Ok(_) => {
                            let overview = build_history_overview_locked(&mut guard, lang)?;
                            let _ = tx.send(HistoryEvent::Action {
                                generation,
                                action: Action::HistoryOverviewLoaded(Box::new(overview)),
                            });
                            let _ = tx.send(HistoryEvent::Action {
                                generation,
                                action: Action::HistoryOperationFinished {
                                    level: ToastLevel::Success,
                                    message: "History restored".into(),
                                },
                            });
                            let _ = tx.send(HistoryEvent::Action {
                                generation,
                                action: Action::Refresh(PaneId::Left),
                            });
                            let _ = tx.send(HistoryEvent::Action {
                                generation,
                                action: Action::Refresh(PaneId::Right),
                            });
                        }
                        Err(HistoryError::StalePlan(_)) => {
                            let plan = guard.plan_restore(SnapshotId(target))?;
                            let view = build_restore_plan_view(&guard, &plan, lang)?;
                            let _ = tx.send(HistoryEvent::Action {
                                generation,
                                action: Action::HistoryStalePreview(Box::new(
                                    HistoryStalePreview {
                                        restore_plan: Some(view),
                                        merge_plan: None,
                                        message:
                                            "Folder changed — impact refreshed. Confirm again."
                                                .into(),
                                    },
                                )),
                            });
                        }
                        Err(err) => {
                            if let Ok(overview) = overview_from_store(&guard, lang) {
                                let _ = tx.send(HistoryEvent::Action {
                                    generation,
                                    action: Action::HistoryOverviewLoaded(Box::new(overview)),
                                });
                            }
                            let _ = tx.send(HistoryEvent::Action {
                                generation,
                                action: Action::HistoryOperationFinished {
                                    level: ToastLevel::Error,
                                    message: format!("History restore failed: {err}"),
                                },
                            });
                        }
                    }
                    Ok(())
                })();
                if let Err(err) = result {
                    let _ = tx.send(HistoryEvent::Action {
                        generation,
                        action: Action::HistoryOperationFinished {
                            level: ToastLevel::Error,
                            message: format!("History restore failed: {err}"),
                        },
                    });
                }
                wake_ui(raw);
            });
        }

        fn spawn_history_toggle_pin(&mut self, snapshot_id: u64, pinned: bool) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<Snapshot, HistoryError> {
                    let mut guard = lock_history(&store)?;
                    guard.set_snapshot_pinned(SnapshotId(snapshot_id), pinned)
                })();
                match result {
                    Ok(snapshot) => {
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryPinStateUpdated {
                                snapshot_id: snapshot.id.0,
                                pinned: snapshot.pinned,
                            },
                        });
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOperationFinished {
                                level: ToastLevel::Success,
                                message: if snapshot.pinned {
                                    "Pinned point".into()
                                } else {
                                    "Unpinned point".into()
                                },
                            },
                        });
                    }
                    Err(err) => {
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOperationFinished {
                                level: ToastLevel::Error,
                                message: format!("Could not change pin: {err}"),
                            },
                        });
                    }
                }
                wake_ui(raw);
            });
        }

        fn spawn_history_save_as(&mut self, target: u64) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<core_history::SaveAsOutcome, HistoryError> {
                    let mut guard = lock_history(&store)?;
                    let stamp = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|duration| duration.as_millis())
                        .unwrap_or_default();
                    let destination = guard
                        .data_dir()
                        .join("save-as")
                        .join(format!("saved-{target}-{stamp}"));
                    guard.save_snapshot_as(SnapshotId(target), &destination)
                })();
                let action = match result {
                    Ok(saved) => Action::HistoryOperationFinished {
                        level: ToastLevel::Success,
                        message: format!("Save-as copy created: {}", saved.destination),
                    },
                    Err(err) => Action::HistoryOperationFinished {
                        level: ToastLevel::Error,
                        message: format!("Could not save a copy: {err}"),
                    },
                };
                let _ = tx.send(HistoryEvent::Action { generation, action });
                wake_ui(raw);
            });
        }

        fn spawn_history_create_point(&mut self) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            let lang = self.lang;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<HistoryOverview, HistoryError> {
                    let mut guard = lock_history(&store)?;
                    guard.create_restore_point(None)?;
                    build_history_overview_locked(&mut guard, lang)
                })();
                match result {
                    Ok(overview) => {
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOverviewLoaded(Box::new(overview)),
                        });
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOperationFinished {
                                level: ToastLevel::Success,
                                message: "Restore point created".into(),
                            },
                        });
                    }
                    Err(err) => {
                        if let Ok(guard) = lock_history(&store) {
                            if let Ok(overview) = overview_from_store(&guard, lang) {
                                let _ = tx.send(HistoryEvent::Action {
                                    generation,
                                    action: Action::HistoryOverviewLoaded(Box::new(overview)),
                                });
                            }
                        }
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOperationFinished {
                                level: ToastLevel::Error,
                                message: format!("Could not create restore point: {err}"),
                            },
                        });
                    }
                }
                wake_ui(raw);
            });
        }

        fn spawn_history_plan_merge(&mut self, other: u64) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            let lang = self.lang;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<Action, HistoryError> {
                    let mut guard = lock_history(&store)?;
                    let plan = guard.plan_merge(SnapshotId(other))?;
                    let view = build_merge_plan_view(&guard, &plan, lang)?;
                    Ok(Action::HistoryMergePlanReady(Box::new(view)))
                })();
                let action = result.unwrap_or_else(|err| Action::HistoryOperationFinished {
                    level: ToastLevel::Error,
                    message: format!("Could not merge plans: {err}"),
                });
                let _ = tx.send(HistoryEvent::Action { generation, action });
                wake_ui(raw);
            });
        }

        fn spawn_history_merge(
            &mut self,
            other: u64,
            choice: HistoryMergeChoice,
            plan_token: String,
        ) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let policy = match choice {
                HistoryMergeChoice::Clean => MergePolicy::RequireClean,
                HistoryMergeChoice::KeepCurrent => MergePolicy::PreferCurrent,
                HistoryMergeChoice::TakeOther => MergePolicy::PreferOther,
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            let lang = self.lang;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<(), HistoryError> {
                    let mut guard = lock_history(&store)?;
                    match guard.execute_merge_plan(&plan_token, policy) {
                        Ok(_) => {
                            let overview = build_history_overview_locked(&mut guard, lang)?;
                            let _ = tx.send(HistoryEvent::Action {
                                generation,
                                action: Action::HistoryOverviewLoaded(Box::new(overview)),
                            });
                            let _ = tx.send(HistoryEvent::Action {
                                generation,
                                action: Action::HistoryOperationFinished {
                                    level: ToastLevel::Success,
                                    message: "Plans merged".into(),
                                },
                            });
                            let _ = tx.send(HistoryEvent::Action {
                                generation,
                                action: Action::Refresh(PaneId::Left),
                            });
                            let _ = tx.send(HistoryEvent::Action {
                                generation,
                                action: Action::Refresh(PaneId::Right),
                            });
                        }
                        Err(HistoryError::StalePlan(_)) => {
                            let plan = guard.plan_merge(SnapshotId(other))?;
                            let view = build_merge_plan_view(&guard, &plan, lang)?;
                            let _ = tx.send(HistoryEvent::Action {
                                generation,
                                action: Action::HistoryStalePreview(Box::new(
                                    HistoryStalePreview {
                                        restore_plan: None,
                                        merge_plan: Some(view),
                                        message:
                                            "Plans changed — merge impact refreshed. Confirm again."
                                                .into(),
                                    },
                                )),
                            });
                        }
                        Err(err) => {
                            if let Ok(overview) = overview_from_store(&guard, lang) {
                                let _ = tx.send(HistoryEvent::Action {
                                    generation,
                                    action: Action::HistoryOverviewLoaded(Box::new(overview)),
                                });
                            }
                            let _ = tx.send(HistoryEvent::Action {
                                generation,
                                action: Action::HistoryOperationFinished {
                                    level: ToastLevel::Error,
                                    message: format!("Could not merge plans: {err}"),
                                },
                            });
                        }
                    }
                    Ok(())
                })();
                if let Err(err) = result {
                    let _ = tx.send(HistoryEvent::Action {
                        generation,
                        action: Action::HistoryOperationFinished {
                            level: ToastLevel::Error,
                            message: format!("Could not merge plans: {err}"),
                        },
                    });
                }
                wake_ui(raw);
            });
        }

        fn spawn_history_plan_gc(&mut self, forget_undo_links: bool) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<Action, HistoryError> {
                    let guard = lock_history(&store)?;
                    let preview = guard.gc_preview_with(forget_undo_links)?;
                    Ok(Action::HistoryGcPlanReady(Box::new(build_gc_plan_view(
                        preview,
                        forget_undo_links,
                    ))))
                })();
                let action = result.unwrap_or_else(|err| Action::HistoryOperationFinished {
                    level: ToastLevel::Error,
                    message: format!("Could not clean history: {err}"),
                });
                let _ = tx.send(HistoryEvent::Action { generation, action });
                wake_ui(raw);
            });
        }

        fn spawn_history_gc(&mut self, forget_undo_links: bool) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            let lang = self.lang;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<HistoryOverview, HistoryError> {
                    let mut guard = lock_history(&store)?;
                    let _report = guard.garbage_collect_with(forget_undo_links)?;
                    overview_from_store(&guard, lang)
                })();
                match result {
                    Ok(overview) => {
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOverviewLoaded(Box::new(overview)),
                        });
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOperationFinished {
                                level: ToastLevel::Success,
                                message: "Old history cleaned".into(),
                            },
                        });
                    }
                    Err(err) => {
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOperationFinished {
                                level: ToastLevel::Error,
                                message: format!("Could not clean history: {err}"),
                            },
                        });
                    }
                }
                wake_ui(raw);
            });
        }

        fn spawn_history_retry_recovery(&mut self) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            let lang = self.lang;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<(), HistoryError> {
                    let mut guard = lock_history(&store)?;
                    if let Some(view) = guard.retry_recovery()? {
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryRecoveryViewLoaded(Box::new(
                                build_recovery_view(&view),
                            )),
                        });
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOperationFinished {
                                level: ToastLevel::Warning,
                                message:
                                    "Recovery still needs a decision — original backup was kept."
                                        .into(),
                            },
                        });
                    } else {
                        let overview = build_history_overview_locked(&mut guard, lang)?;
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOverviewLoaded(Box::new(overview)),
                        });
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::HistoryOperationFinished {
                                level: ToastLevel::Success,
                                message: "Recovery resolved".into(),
                            },
                        });
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::Refresh(PaneId::Left),
                        });
                        let _ = tx.send(HistoryEvent::Action {
                            generation,
                            action: Action::Refresh(PaneId::Right),
                        });
                    }
                    Ok(())
                })();
                if let Err(err) = result {
                    let _ = tx.send(HistoryEvent::Action {
                        generation,
                        action: Action::HistoryOperationFinished {
                            level: ToastLevel::Error,
                            message: format!("Recovery failed: {err}"),
                        },
                    });
                }
                wake_ui(raw);
            });
        }

        fn spawn_history_accept_recovery(&mut self) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            let lang = self.lang;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<(), HistoryError> {
                    let mut guard = lock_history(&store)?;
                    guard.accept_recovery_current()?;
                    let overview = build_history_overview_locked(&mut guard, lang)?;
                    let _ = tx.send(HistoryEvent::Action {
                        generation,
                        action: Action::HistoryOverviewLoaded(Box::new(overview)),
                    });
                    let _ = tx.send(HistoryEvent::Action {
                        generation,
                        action: Action::HistoryOperationFinished {
                            level: ToastLevel::Success,
                            message: "Recovery accepted — current files were saved".into(),
                        },
                    });
                    let _ = tx.send(HistoryEvent::Action {
                        generation,
                        action: Action::Refresh(PaneId::Left),
                    });
                    let _ = tx.send(HistoryEvent::Action {
                        generation,
                        action: Action::Refresh(PaneId::Right),
                    });
                    Ok(())
                })();
                if let Err(err) = result {
                    let _ = tx.send(HistoryEvent::Action {
                        generation,
                        action: Action::HistoryOperationFinished {
                            level: ToastLevel::Error,
                            message: format!("Recovery failed: {err}"),
                        },
                    });
                }
                wake_ui(raw);
            });
        }

        fn spawn_history_export_recovery(&mut self) {
            let Some((generation, store)) = self.history_handle() else {
                return;
            };
            let tx = self.history_tx.clone();
            let raw = self.hwnd.0 as isize;
            self.runtime.spawn_blocking(move || {
                let result = (|| -> Result<core_history::RecoveryExport, HistoryError> {
                    let mut guard = lock_history(&store)?;
                    let stamp = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|duration| duration.as_millis())
                        .unwrap_or_default();
                    let dest = guard
                        .data_dir()
                        .join("recovery-exports")
                        .join(format!("recovery-{stamp}"));
                    guard.export_recovery_bundle(&dest)
                })();
                let action = match result {
                    Ok(export) => Action::HistoryOperationFinished {
                        level: ToastLevel::Info,
                        message: format!("Recovery copy saved: {}", export.destination),
                    },
                    Err(err) => Action::HistoryOperationFinished {
                        level: ToastLevel::Error,
                        message: format!("Recovery failed: {err}"),
                    },
                };
                let _ = tx.send(HistoryEvent::Action { generation, action });
                wake_ui(raw);
            });
        }

        fn spawn_compare_scan(&mut self, token: u64, source_root: String, target_root: String) {
            let cancel = Arc::new(AtomicBool::new(false));
            self.compare_cancels.insert(token, Arc::clone(&cancel));
            let tx = self.action_tx.clone();
            let raw = self.hwnd.0 as isize;
            self.runtime.spawn_blocking(move || {
                let result = consolidate::compare_observed(
                    &source_root,
                    &target_root,
                    |progress| {
                        if progress.entries != 1 && progress.entries % 16 != 0 {
                            return;
                        }
                        let stage = match progress.stage {
                            consolidate::ScanStage::Source => CompareProgressStage::Source,
                            consolidate::ScanStage::Target => CompareProgressStage::Target,
                            consolidate::ScanStage::Plan => CompareProgressStage::Plan,
                        };
                        let _ = tx.send(Action::Compare(CompareAction::Progress {
                            token,
                            stage,
                            entries: progress.entries,
                        }));
                        wake_ui(raw);
                    },
                    || cancel.load(Ordering::SeqCst),
                );
                let action = match result {
                    Ok(report) => Action::Compare(CompareAction::ScanReady {
                        token,
                        result: compare_result_view(&report),
                    }),
                    Err(OpsError::Cancelled) => {
                        Action::Compare(CompareAction::ScanCancelled { token })
                    }
                    Err(error) => Action::Compare(CompareAction::ScanFailed {
                        token,
                        message: error.to_string(),
                    }),
                };
                let _ = tx.send(action);
                wake_ui(raw);
            });
        }

        fn spawn_compare_plan(&mut self, token: u64, target: String, roots: Vec<String>) {
            let cancel = Arc::new(AtomicBool::new(false));
            self.compare_cancels.insert(token, Arc::clone(&cancel));
            let tx = self.action_tx.clone();
            let raw = self.hwnd.0 as isize;
            let plans = Arc::clone(&self.compare_plans);
            self.runtime.spawn(async move {
                let progress_tx = tx.clone();
                let progress_cancel = Arc::clone(&cancel);
                let result = tokio::task::spawn_blocking(move || {
                    consolidate::plan_observed(
                        &target,
                        &roots,
                        |progress| {
                            if progress.entries != 1 && progress.entries % 16 != 0 {
                                return;
                            }
                            let _ = progress_tx.send(Action::Compare(CompareAction::Progress {
                                token,
                                stage: CompareProgressStage::Plan,
                                entries: progress.entries,
                            }));
                            wake_ui(raw);
                        },
                        || progress_cancel.load(Ordering::SeqCst),
                    )
                })
                .await;
                let action = match result {
                    Err(join) => Action::Compare(CompareAction::PlanFailed {
                        token,
                        message: format!("Plan worker interrupted: {join}"),
                    }),
                    Ok(Ok(preview)) => match preview.plan.available().await {
                        Ok(free) => {
                            let view = compare_plan_view(&preview, free);
                            let stored = match plans.lock() {
                                Ok(mut map) => {
                                    map.insert(token, preview.plan);
                                    true
                                }
                                Err(_) => false,
                            };
                            if stored {
                                Action::Compare(CompareAction::PlanReady { token, plan: view })
                            } else {
                                Action::Compare(CompareAction::PlanFailed {
                                    token,
                                    message: "Plan store is unavailable; preview again".into(),
                                })
                            }
                        }
                        Err(error) => Action::Compare(CompareAction::PlanFailed {
                            token,
                            message: error.to_string(),
                        }),
                    },
                    Ok(Err(OpsError::Cancelled)) => {
                        Action::Compare(CompareAction::PlanCancelled { token })
                    }
                    Ok(Err(error)) => Action::Compare(CompareAction::PlanFailed {
                        token,
                        message: error.to_string(),
                    }),
                };
                let _ = tx.send(action);
                wake_ui(raw);
            });
        }

        fn spawn_compare_merge(&mut self, token: u64, plan_token: u64) {
            let plan = self
                .compare_plans
                .lock()
                .ok()
                .and_then(|mut map| map.remove(&plan_token));
            let Some(plan) = plan else {
                let _ = self
                    .action_tx
                    .send(Action::Compare(CompareAction::MergeFailed {
                        token,
                        message: "The reviewed plan expired; preview again before merging.".into(),
                    }));
                wake_ui(self.hwnd.0 as isize);
                return;
            };
            let cancel = Arc::new(AtomicBool::new(false));
            self.compare_cancels.insert(token, Arc::clone(&cancel));
            let tx = self.action_tx.clone();
            let raw = self.hwnd.0 as isize;
            let wal = Arc::clone(&self.wal);
            self.runtime.spawn(async move {
                let journal = match wal.lock() {
                    Ok(journal) => journal.clone(),
                    Err(_) => {
                        let _ = tx.send(Action::Compare(CompareAction::MergeFailed {
                            token,
                            message: "Undo journal lock failed; merge not started".into(),
                        }));
                        wake_ui(raw);
                        return;
                    }
                };
                let progress_tx = tx.clone();
                let progress_cancel = Arc::clone(&cancel);
                let result = journal
                    .merge(&plan, None, |_, bytes| {
                        if progress_cancel.load(Ordering::SeqCst) {
                            return Err(OpsError::Cancelled);
                        }
                        let _ = progress_tx.send(Action::Compare(
                            CompareAction::MergeProgress { token, bytes },
                        ));
                        wake_ui(raw);
                        Ok(())
                    })
                    .await;
                let action = match result {
                    Ok(bytes) => match plan.verify() {
                        Ok(()) => {
                            Action::Compare(CompareAction::MergeSucceeded { token, bytes })
                        }
                        Err(error) => Action::Compare(CompareAction::MergeFailed {
                            token,
                            message: format!(
                                "Merge finished but final verification failed; do not treat it as success: {error}"
                            ),
                        }),
                    },
                    Err(OpsError::Cancelled) => {
                        Action::Compare(CompareAction::MergeCancelled { token })
                    }
                    Err(error) => Action::Compare(CompareAction::MergeFailed {
                        token,
                        message: error.to_string(),
                    }),
                };
                let _ = tx.send(action);
                wake_ui(raw);
            });
        }

        fn spawn_assistant_effect(&mut self, effect: AssistantEffect) {
            match effect {
                AssistantEffect::EnumerateDialogs { token } => {
                    let tx = self.action_tx.clone();
                    let raw = self.hwnd.0 as isize;
                    self.runtime.spawn_blocking(move || {
                        let candidates = os_win::dialog_assistant::enumerate_dialogs()
                            .into_iter()
                            .map(assistant_dialog_info)
                            .collect();
                        let _ = tx.send(Action::Assistant(AssistantAction::DialogsLoaded {
                            token,
                            candidates,
                        }));
                        wake_ui(raw);
                    });
                }
                AssistantEffect::AttachDialog { token, window_id } => {
                    let tx = self.action_tx.clone();
                    let raw = self.hwnd.0 as isize;
                    self.runtime.spawn_blocking(move || {
                        let action = match os_win::dialog_assistant::attach_dialog(window_id) {
                            Ok(info) => AssistantAction::Attached {
                                token,
                                dialog: assistant_dialog_info(info),
                            },
                            Err(error) => AssistantAction::AttachFailed {
                                token,
                                message: error.to_string(),
                            },
                        };
                        let _ = tx.send(Action::Assistant(action));
                        wake_ui(raw);
                    });
                }
                AssistantEffect::LoadDirectory { token, path } => {
                    let tx = self.action_tx.clone();
                    let raw = self.hwnd.0 as isize;
                    self.runtime.spawn_blocking(move || {
                        let action =
                            match os_win::dialog_assistant::list_directory_files(&path, 200) {
                                Ok(listing) => AssistantAction::BrowseLoaded {
                                    token,
                                    files: assistant_browse_files(&listing),
                                    total: listing.total,
                                    truncated: listing.truncated,
                                },
                                Err(message) => AssistantAction::BrowseFailed { token, message },
                            };
                        let _ = tx.send(Action::Assistant(action));
                        wake_ui(raw);
                    });
                }
                AssistantEffect::LoadRecent { token } => {
                    let tx = self.action_tx.clone();
                    let raw = self.hwnd.0 as isize;
                    self.runtime.spawn_blocking(move || {
                        let action = match os_win::dialog_assistant::list_recent_downloads(60) {
                            Ok(listing) => AssistantAction::BrowseLoaded {
                                token,
                                files: assistant_browse_files(&listing),
                                total: listing.total,
                                truncated: listing.truncated,
                            },
                            Err(message) => AssistantAction::BrowseFailed { token, message },
                        };
                        let _ = tx.send(Action::Assistant(action));
                        wake_ui(raw);
                    });
                }
                AssistantEffect::RecheckStaging { token, paths } => {
                    let tx = self.action_tx.clone();
                    let raw = self.hwnd.0 as isize;
                    self.runtime.spawn_blocking(move || {
                        let valid = os_win::dialog_assistant::check_staged_paths(&paths);
                        let _ = tx.send(Action::Assistant(AssistantAction::StagingChecked {
                            token,
                            valid,
                        }));
                        wake_ui(raw);
                    });
                }
                AssistantEffect::Navigate {
                    token,
                    window_id,
                    pid,
                    path,
                } => {
                    let tx = self.action_tx.clone();
                    let raw = self.hwnd.0 as isize;
                    self.runtime.spawn_blocking(move || {
                        let action = match os_win::dialog_assistant::navigate_to(
                            window_id,
                            pid,
                            &path.replace('/', "\\"),
                        ) {
                            Ok(()) => AssistantAction::DialogActionDone { token },
                            Err(error) => AssistantAction::DialogActionFailed {
                                token,
                                message: error.to_string(),
                            },
                        };
                        let _ = tx.send(Action::Assistant(action));
                        wake_ui(raw);
                    });
                }
                AssistantEffect::FillFileName {
                    token,
                    window_id,
                    pid,
                    path,
                } => {
                    let tx = self.action_tx.clone();
                    let raw = self.hwnd.0 as isize;
                    self.runtime.spawn_blocking(move || {
                        let action =
                            match os_win::dialog_assistant::set_file_name(window_id, pid, &path) {
                                Ok(()) => AssistantAction::DialogActionDone { token },
                                Err(error) => AssistantAction::DialogActionFailed {
                                    token,
                                    message: error.to_string(),
                                },
                            };
                        let _ = tx.send(Action::Assistant(action));
                        wake_ui(raw);
                    });
                }
                AssistantEffect::CopyPath { path } => {
                    copy_text_to_clipboard(self.hwnd, &path);
                }
                AssistantEffect::ReadClipboardImage { token } => {
                    let tx = self.action_tx.clone();
                    let raw = self.hwnd.0 as isize;
                    let pngs = Arc::clone(&self.image_pngs);
                    if let Ok(mut map) = pngs.lock() {
                        map.clear();
                        map.insert(token, Arc::default());
                    }
                    self.runtime.spawn_blocking(move || {
                        let result = read_clipboard_dib()
                            .and_then(|dib| {
                                core_media::dib_to_bmp(&dib).ok_or_else(|| {
                                    "Could not parse the clipboard DIB header.".to_string()
                                })
                            })
                            .and_then(|bmp| {
                                core_media::normalize_image(
                                    &bmp,
                                    64 * 1024 * 1024,
                                    64 * 1024 * 1024,
                                    8192,
                                    320,
                                    256 * 1024 * 1024,
                                )
                                .map_err(|error| error.to_string())
                            });
                        let action = match result {
                            Ok(image) => {
                                let width = image.width;
                                let height = image.height;
                                let preview_width = image.preview_width;
                                let preview_height = image.preview_height;
                                let png_len = image.png.len();
                                let preview = PreviewBitmap {
                                    width: preview_width,
                                    height: preview_height,
                                    bgra: Arc::from(image.preview_bgra),
                                };
                                if let Ok(mut map) = pngs.lock() {
                                    // Discard late results after a close, cancellation or newer request.
                                    if let Some(slot) = map.get_mut(&token) {
                                        *slot = Arc::new(image.png);
                                    }
                                }
                                AssistantAction::ImagePreviewReady {
                                    token,
                                    width,
                                    height,
                                    preview,
                                    png_len,
                                }
                            }
                            Err(message) => AssistantAction::ImagePreviewFailed { token, message },
                        };
                        let _ = tx.send(Action::Assistant(action));
                        wake_ui(raw);
                    });
                }
                AssistantEffect::CreateTempPng { token, image_token } => {
                    let tx = self.action_tx.clone();
                    let raw = self.hwnd.0 as isize;
                    let pngs = Arc::clone(&self.image_pngs);
                    let store = Arc::clone(&self.temp_pngs);
                    self.runtime.spawn_blocking(move || {
                        let bytes = pngs.lock().ok().and_then(|map| {
                            map.get(&image_token).filter(|png| !png.is_empty()).cloned()
                        });
                        let action = match bytes {
                            Some(bytes) => {
                                let created = match store.lock() {
                                    Ok(mut store) => {
                                        store.create_png(&bytes).map_err(|error| error.to_string())
                                    }
                                    Err(_) => Err("Temporary PNG store lock failed.".into()),
                                };
                                match created {
                                    Ok(path) => AssistantAction::TempPngCreated {
                                        token,
                                        name: path
                                            .file_name()
                                            .map(|name| name.to_string_lossy().into_owned())
                                            .unwrap_or_default(),
                                        path: path.to_string_lossy().into_owned(),
                                    },
                                    Err(message) => {
                                        AssistantAction::TempPngFailed { token, message }
                                    }
                                }
                            }
                            None => AssistantAction::TempPngFailed {
                                token,
                                message: "The image preview expired; paste the image again.".into(),
                            },
                        };
                        let _ = tx.send(Action::Assistant(action));
                        wake_ui(raw);
                    });
                }
                AssistantEffect::BeginDrag { paths } => {
                    self.assistant_drag_paths = paths
                        .into_iter()
                        .filter(|path| Path::new(path).is_absolute())
                        .map(|path| VfsPath::from_raw(&path))
                        .collect();
                    self.assistant_drag_armed = !self.assistant_drag_paths.is_empty();
                }
            }
        }

        fn assistant_dpi(&self) -> f32 {
            self.assistant_renderer
                .as_ref()
                .map_or(96.0, D2DRenderer::dpi)
        }

        fn assistant_dip_from_px(&self, x_px: f32, y_px: f32) -> (f32, f32) {
            let scale = (self.assistant_dpi() / 96.0).max(1.0);
            (x_px / scale, y_px / scale)
        }

        fn assistant_viewport_dips(&self) -> (f32, f32) {
            self.assistant_renderer.as_ref().map_or(
                (
                    app_win::assistant_window::ASSISTANT_WIDTH_DIP as f32,
                    app_win::assistant_window::ASSISTANT_HEIGHT_DIP as f32,
                ),
                D2DRenderer::viewport_dips,
            )
        }

        fn invalidate_assistant_view(&self) {
            if let Some(hwnd) = self.assistant_hwnd {
                if !hwnd.0.is_null() {
                    let _ = unsafe { InvalidateRect(hwnd, None, false) };
                }
            }
        }

        /// Creates or destroys the independent top-level assistant HWND to match the
        /// pure state's `open` flag, and repositions it when the bound dialog changes.
        fn sync_assistant_window(&mut self) {
            if self.hwnd.0.is_null() {
                return;
            }
            if !self.state.dialog_assistant_open() {
                if self.assistant_hwnd.is_some() {
                    self.destroy_assistant_window();
                }
                return;
            }
            if self.assistant_hwnd.is_none() {
                self.create_assistant_window();
                if self.assistant_hwnd.is_none() {
                    // Avoid retrying a failed graphics initialization on every
                    // state update. A fresh toolbar click may retry explicitly.
                    self.dispatch_action(Action::Assistant(AssistantAction::Close));
                    self.dispatch_action(Action::ShowToast {
                        level: ToastLevel::Error,
                        text: i18n::assistant_window_failed(self.lang).to_owned(),
                    });
                    return;
                }
            }
            if self.assistant_hwnd.is_some() {
                let anchor = self
                    .state
                    .dialog_assistant()
                    .attached
                    .as_ref()
                    .map(|dialog| dialog.window_id)
                    .unwrap_or(0);
                if anchor != self.assistant_anchor {
                    if self.assistant_anchor != 0 {
                        os_win::dialog_assistant::release_dialog(self.assistant_anchor);
                    }
                    self.assistant_anchor = anchor;
                    self.position_assistant_window();
                }
            }
        }

        fn create_assistant_window(&mut self) {
            let Ok(hinstance) = (unsafe { GetModuleHandleW(None) }) else {
                error!("Could not get the module handle for the dialog assistant");
                return;
            };
            let title = HSTRING::from(format!("FolioTrail · {}", i18n::assistant_title(self.lang)));
            let ptr = self as *mut AppController;
            let dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96) as u32;
            let (width, height) = app_win::assistant_window::default_size(dpi);
            // SAFETY: the controller pointer is boxed for the whole message loop and is
            // stored in GWLP_USERDATA by the new window inside WM_NCCREATE. The class is
            // registered with assistant_wnd_proc in `run`.
            let created = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                    w!("FolioTrailDialogAssistantWindow"),
                    PCWSTR(title.as_ptr()),
                    WS_POPUP | WS_THICKFRAME,
                    0,
                    0,
                    width,
                    height,
                    None,
                    None,
                    hinstance,
                    Some(ptr.cast()),
                )
            };
            match created {
                Ok(hwnd) => {
                    self.assistant_hwnd = Some(hwnd);
                    if self.assistant_renderer.is_none() {
                        error!("Dialog assistant renderer could not be initialized");
                        self.destroy_assistant_window();
                        return;
                    }
                    self.assistant_anchor = self
                        .state
                        .dialog_assistant()
                        .attached
                        .as_ref()
                        .map(|dialog| dialog.window_id)
                        .unwrap_or(0);
                    self.position_assistant_window();
                    self.set_assistant_visible(true);
                    let _ = unsafe { InvalidateRect(hwnd, None, false) };
                }
                Err(error) => {
                    error!(%error, "Failed to create the dialog assistant window");
                }
            }
        }

        fn destroy_assistant_window(&mut self) {
            if let Some(hwnd) = self.assistant_hwnd.take() {
                let _ = unsafe { KillTimer(hwnd, ASSISTANT_TIMER_ID) };
                let _ = unsafe { DestroyWindow(hwnd) };
            }
            self.assistant_renderer = None;
            self.assistant_hover = None;
            self.assistant_tracking_mouse = false;
            self.assistant_visible = false;
            self.assistant_anchor = 0;
            self.assistant_anchor_rect = None;
            self.assistant_drag_armed = false;
            self.assistant_drag_paths.clear();
        }

        /// Places the assistant adjacent to the bound dialog (or beside the main window
        /// when nothing is attached), clamped to the monitor work area of that anchor.
        fn position_assistant_window(&mut self) {
            let Some(hwnd) = self.assistant_hwnd else {
                return;
            };
            let mut current_rect = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut current_rect) }.is_err() {
                return;
            }
            let desired = (
                current_rect.right.saturating_sub(current_rect.left),
                current_rect.bottom.saturating_sub(current_rect.top),
            );
            if desired.0 < 1 || desired.1 < 1 {
                return;
            }
            let anchor_hwnd = self
                .state
                .dialog_assistant()
                .attached
                .as_ref()
                .map(|dialog| HWND(dialog.window_id as usize as *mut std::ffi::c_void))
                .unwrap_or(self.hwnd);
            let mut anchor_rect = RECT::default();
            if unsafe { GetWindowRect(anchor_hwnd, &mut anchor_rect) }.is_err() {
                return;
            }
            // SAFETY: read-only monitor/work-area query for the anchor window.
            let monitor = unsafe { MonitorFromWindow(anchor_hwnd, MONITOR_DEFAULTTONEAREST) };
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
                return;
            }
            let dialog_rect = app_win::assistant_window::RectI::new(
                anchor_rect.left,
                anchor_rect.top,
                anchor_rect.right,
                anchor_rect.bottom,
            );
            let work = app_win::assistant_window::RectI::new(
                info.rcWork.left,
                info.rcWork.top,
                info.rcWork.right,
                info.rcWork.bottom,
            );
            let dpi = self.assistant_dpi().max(96.0) as u32;
            let gap = app_win::assistant_window::scale_dip(
                app_win::assistant_window::ASSISTANT_GAP_DIP,
                dpi,
            );
            let placed = app_win::assistant_window::place_adjacent(dialog_rect, desired, work, gap);
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    None,
                    placed.left,
                    placed.top,
                    placed.width(),
                    placed.height(),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                )
            };
            if self.state.dialog_assistant().attached.is_some() {
                self.assistant_anchor_rect = Some((
                    anchor_rect.left,
                    anchor_rect.top,
                    anchor_rect.right,
                    anchor_rect.bottom,
                ));
            } else {
                self.assistant_anchor_rect = None;
            }
        }

        fn set_assistant_visible(&mut self, visible: bool) {
            let Some(hwnd) = self.assistant_hwnd else {
                return;
            };
            if self.assistant_visible == visible {
                return;
            }
            if visible {
                // SAFETY: SW_SHOWNOACTIVATE shows the window without stealing focus.
                let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            } else {
                // SAFETY: hide the companion; the HWND and renderer remain alive for
                // instant re-show when the bound dialog returns to the foreground.
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
                self.assistant_hover = None;
                self.assistant_tracking_mouse = false;
            }
            self.assistant_visible = visible;
        }

        fn on_assistant_timer(&mut self) {
            if !self.state.dialog_assistant_open() {
                return;
            }
            let Some(hwnd) = self.assistant_hwnd else {
                return;
            };
            if self.state.dialog_assistant().enabled {
                let previous = self.state.dialog_assistant().places.clone();
                self.state.rebuild_assistant_places();
                if previous != self.state.dialog_assistant().places {
                    self.invalidate_assistant_view();
                }
            }
            let mut dialog_hwnd = HWND::default();
            let mut target_minimized = false;
            if let Some(attached) = self.state.dialog_assistant().attached.clone() {
                if !os_win::dialog_assistant::dialog_alive(attached.window_id, attached.pid) {
                    os_win::dialog_assistant::release_dialog(attached.window_id);
                    self.dispatch_action(Action::Assistant(AssistantAction::DialogClosed));
                    return;
                }
                dialog_hwnd = HWND(attached.window_id as usize as *mut std::ffi::c_void);
                target_minimized = unsafe { IsIconic(dialog_hwnd) }.as_bool();
            }
            let foreground = unsafe { GetForegroundWindow() };
            let picker_foreground = self.state.dialog_assistant().enabled
                && dialog_hwnd.0.is_null()
                && os_win::dialog_assistant::is_file_dialog(foreground);
            if picker_foreground
                && !self.state.dialog_assistant().enumerating
                && !self.state.dialog_assistant().attaching
                && !self
                    .state
                    .dialog_assistant()
                    .candidates
                    .iter()
                    .any(|candidate| candidate.window_id == foreground.0 as usize as u64)
            {
                self.dispatch_action(Action::Assistant(AssistantAction::EnumerateDialogs));
            }
            let owner_foreground = picker_foreground
                || foreground == hwnd
                || foreground == self.hwnd
                || (!dialog_hwnd.0.is_null() && foreground == dialog_hwnd);
            let want =
                app_win::assistant_window::should_show(true, target_minimized, owner_foreground);
            if want {
                if !self.assistant_visible {
                    self.set_assistant_visible(true);
                    self.position_assistant_window();
                } else if let Some(attached) = self.state.dialog_assistant().attached.as_ref() {
                    let target = HWND(attached.window_id as usize as *mut std::ffi::c_void);
                    let mut current = RECT::default();
                    if unsafe { GetWindowRect(target, &mut current) }.is_ok() {
                        let rect = app_win::assistant_window::RectI::new(
                            current.left,
                            current.top,
                            current.right,
                            current.bottom,
                        );
                        if app_win::assistant_window::rect_changed(self.assistant_anchor_rect, rect)
                        {
                            self.position_assistant_window();
                        }
                    }
                }
            } else if self.assistant_visible {
                self.set_assistant_visible(false);
            }
        }

        fn handle_assistant_key(&mut self, vk: u16, shift: bool) {
            if vk == u16::from(b'V') && key_down(VK_CONTROL.0) {
                let ui = self.state.dialog_assistant();
                if !ui.enabled {
                    return;
                }
                let action = if ui
                    .attached
                    .as_ref()
                    .is_some_and(|d| d.kind == AssistantDialogKind::Open)
                {
                    AssistantAction::QuickImage
                } else {
                    self.dispatch_action(Action::Assistant(AssistantAction::SelectTab(
                        AssistantTab::Image,
                    )));
                    AssistantAction::PasteImage
                };
                self.dispatch_action(Action::Assistant(action));
                return;
            }
            if vk == VK_RETURN.0 && self.state.dialog_assistant().tab == AssistantTab::Places {
                if let Some(index) = self.state.dialog_assistant().selected_place {
                    self.dispatch_action(Action::Assistant(AssistantAction::JumpToPlace(index)));
                }
                return;
            }
            if vk == VK_ESCAPE.0 {
                self.dispatch_action(Action::Assistant(AssistantAction::Escape));
            } else if vk == VK_TAB.0 {
                let tabs = AssistantTab::ALL;
                let current = self.state.dialog_assistant().tab;
                let position = tabs.iter().position(|tab| *tab == current).unwrap_or(0);
                let next = if shift {
                    (position + tabs.len() - 1) % tabs.len()
                } else {
                    (position + 1) % tabs.len()
                };
                self.dispatch_action(Action::Assistant(AssistantAction::SelectTab(tabs[next])));
            } else if vk == VK_UP.0 || vk == VK_DOWN.0 {
                let tab = self.state.dialog_assistant().tab;
                let action = match tab {
                    AssistantTab::Places => {
                        let (len, current) = {
                            let ui = self.state.dialog_assistant();
                            (ui.places.len(), ui.selected_place)
                        };
                        if len == 0 {
                            None
                        } else {
                            let next = if vk == VK_UP.0 {
                                current.map_or(len - 1, |p| p.saturating_sub(1))
                            } else {
                                current.map_or(0, |p| (p + 1).min(len - 1))
                            };
                            Some(AssistantAction::SelectPlace(next))
                        }
                    }
                    AssistantTab::Staging => {
                        let (len, current) = {
                            let ui = self.state.dialog_assistant();
                            (ui.staging.len(), ui.selected_staged)
                        };
                        if len == 0 {
                            None
                        } else {
                            let next = if vk == VK_UP.0 {
                                current.map_or(len - 1, |p| p.saturating_sub(1))
                            } else {
                                current.map_or(0, |p| (p + 1).min(len - 1))
                            };
                            Some(AssistantAction::SelectStaged(next))
                        }
                    }
                    AssistantTab::Image => None,
                };
                if let Some(action) = action {
                    self.dispatch_action(Action::Assistant(action));
                }
            }
        }

        fn maybe_auto_checkpoint_history(&mut self) {
            if self.state.history_open() {
                return;
            }
            let Some(session) = &self.history_session else {
                return;
            };
            let Some(tab) = self.state.pane(self.state.active_pane).active() else {
                return;
            };
            if tab.path.is_virtual() || tab.path.is_archive() {
                return;
            }
            let origin_path = PathBuf::from(tab.path.to_platform_display(true));
            if origin_path != session.origin_path
                || self.last_history_checkpoint.elapsed() < Duration::from_millis(800)
            {
                return;
            }
            self.last_history_checkpoint = Instant::now();
            let store = Arc::clone(&session.store);
            self.runtime.spawn_blocking(move || {
                if let Ok(mut guard) = lock_history(&store) {
                    if let Err(err) = guard.sync() {
                        error!(error = %err, "Background history checkpoint failed");
                    }
                }
            });
        }

        fn drain_async_actions(&mut self) {
            self.drain_history_events();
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

        let (left_start, right_start, smoke_exit_ms, open_compare) = parse_cli_args();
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

        let assistant_class = w!("FolioTrailDialogAssistantWindow");
        let assistant_wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(assistant_wnd_proc),
            hInstance: hinstance.into(),
            // SAFETY: Standard arrow cursor.
            hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }?,
            lpszClassName: assistant_class,
            ..Default::default()
        };
        // SAFETY: Registers the separate top-level assistant class. A failure only
        // disables the optional floating window; the main application still runs.
        if unsafe { RegisterClassExW(&assistant_wc) } == 0 {
            error!("Failed to register the dialog assistant window class");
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
        let smoke_assistant = smoke_exit_ms.is_some()
            && std::env::var("FOLIOTRAIL_SMOKE_ASSISTANT").as_deref() == Ok("1");
        // --compare only opens the sheet. Automated scanning is restricted to
        // the explicit, timed smoke test with two caller-supplied directories.
        let smoke_compare = open_compare
            && !smoke_assistant
            && smoke_exit_ms.is_some()
            && std::env::var("FOLIOTRAIL_SMOKE_COMPARE").as_deref() == Ok("1");
        if open_compare && !smoke_assistant {
            // SAFETY: the controller lives until the message loop exits.
            unsafe { (*controller_ptr).dispatch_action(Action::Compare(CompareAction::Open)) };
            if smoke_compare {
                // SAFETY: as above. The scan is read-only and never starts a merge.
                unsafe {
                    (*controller_ptr).dispatch_action(Action::Compare(CompareAction::StartScan))
                };
            }
        }
        if smoke_assistant {
            // SAFETY: the controller remains alive until the message loop exits.
            unsafe { (*controller_ptr).dispatch_action(Action::Assistant(AssistantAction::Open)) };
        }
        // SAFETY: Blocking Win32 message loop -> ~0% idle CPU/GPU usage.
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        // SAFETY: Window destroyed; reclaim controller cleanly.
        let controller = unsafe { Box::from_raw(controller_ptr) };
        if smoke_compare && !controller.comparison_painted {
            return Err(ShellError::CompareFrameMissing);
        }
        if smoke_assistant && !controller.assistant_painted {
            return Err(ShellError::AssistantFrameMissing);
        }
        Ok(())
    }

    fn parse_cli_args() -> (VfsPath, VfsPath, Option<u32>, bool) {
        let mut compare = false;
        let mut positional = Vec::new();
        let mut smoke_exit_ms = None;
        let mut args = std::env::args().skip(1);

        while let Some(arg) = args.next() {
            if arg == "--compare" {
                compare = true;
            } else if arg == "--smoke-exit-ms" {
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

        (left, right, smoke_exit_ms, compare && positional.len() == 2)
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

    /// Window procedure of the standalone dialog-assistant top-level window. It shares the
    /// `AppController`/pure state with the main window but has its own HWND, D2D swap chain,
    /// hover state, timer and input routing. Destroying it never posts a quit message.
    unsafe extern "system" fn assistant_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            // SAFETY: `lparam` points to CREATESTRUCTW supplied by CreateWindowExW.
            let cs = &*(lparam.0 as *const windows::Win32::UI::WindowsAndMessaging::CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut AppController;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        // SAFETY: The controller lives until the main message loop exits; the assistant is
        // destroyed before the controller is reclaimed.
        let ctrl = &mut *ptr;

        match msg {
            // The assistant supplies its own frame and resize hit tests. Keep the
            // client area equal to the placement rectangle, including at high DPI.
            WM_NCCALCSIZE => LRESULT(0),
            windows::Win32::UI::WindowsAndMessaging::WM_GETMINMAXINFO if lparam.0 != 0 => {
                // SAFETY: Windows supplies a writable MINMAXINFO for this message only.
                let info =
                    &mut *(lparam.0 as *mut windows::Win32::UI::WindowsAndMessaging::MINMAXINFO);
                let (w, h) = app_win::assistant_window::minimum_size(GetDpiForWindow(hwnd).max(96));
                info.ptMinTrackSize = POINT { x: w, y: h };
                LRESULT(0)
            }
            WM_CREATE => {
                ctrl.assistant_hwnd = Some(hwnd);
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
                        ctrl.assistant_renderer = Some(renderer);
                    }
                    Err(err) => {
                        error!(error = %err, "Failed to initialize dialog assistant renderer");
                    }
                }
                let _ = SetTimer(hwnd, ASSISTANT_TIMER_ID, 1000, None);
                LRESULT(0)
            }

            WM_SIZE => {
                let w = (lparam.0 & 0xFFFF) as u32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as u32;
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                if let Some(renderer) = &mut ctrl.assistant_renderer {
                    if let Err(err) = renderer.resize(w, h, dpi) {
                        error!(error = %err, "Dialog assistant renderer resize failed");
                    }
                }
                let _ = InvalidateRect(hwnd, None, false);
                LRESULT(0)
            }

            WM_DPICHANGED => {
                let new_dpi = (wparam.0 & 0xFFFF) as f32;
                // SAFETY: `lparam` points to the suggested rectangle from Windows.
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
                if let Some(renderer) = &mut ctrl.assistant_renderer {
                    let _ = renderer.resize(
                        (rc.right - rc.left).max(1) as u32,
                        (rc.bottom - rc.top).max(1) as u32,
                        new_dpi.max(96.0),
                    );
                }
                ctrl.position_assistant_window();
                let _ = InvalidateRect(hwnd, None, false);
                LRESULT(0)
            }

            WM_PAINT => {
                let vm = ctrl.state.view_model();
                let hover = ctrl.assistant_hover;
                if let Some(renderer) = &mut ctrl.assistant_renderer {
                    if let Err(err) = renderer.render_assistant(&vm, hover) {
                        error!(error = %err, "Dialog assistant paint failed");
                    } else if !ctrl.assistant_painted && hwnd != ctrl.hwnd {
                        ctrl.assistant_painted = true;
                        if ctrl.smoke_exit_ms.is_some() {
                            info!("Independent assistant frame presented");
                        }
                    }
                }
                let _ = ValidateRect(hwnd, None);
                LRESULT(0)
            }

            WM_MOUSEMOVE => {
                if !ctrl.assistant_tracking_mouse {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    let _ = TrackMouseEvent(&mut tme);
                    ctrl.assistant_tracking_mouse = true;
                }
                let (x_px, y_px) = mouse_coords(lparam);
                let (x, y) = ctrl.assistant_dip_from_px(x_px, y_px);
                let (w, h) = ctrl.assistant_viewport_dips();
                let vm = ctrl.state.view_model();
                let hover = app_win::assistant_layout::assistant_window_hit_test(w, h, &vm, x, y);
                if hover != ctrl.assistant_hover {
                    ctrl.assistant_hover = hover;
                    let _ = InvalidateRect(hwnd, None, false);
                }
                LRESULT(0)
            }

            WM_MOUSELEAVE => {
                ctrl.assistant_tracking_mouse = false;
                ctrl.assistant_hover = None;
                let _ = InvalidateRect(hwnd, None, false);
                let should_drag = ctrl.assistant_drag_armed
                    && !ctrl.assistant_drag_paths.is_empty()
                    && key_down(1);
                if should_drag {
                    let external = std::mem::take(&mut ctrl.assistant_drag_paths);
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
                } else {
                    ctrl.assistant_drag_paths.clear();
                }
                ctrl.assistant_drag_armed = false;
                LRESULT(0)
            }

            WM_LBUTTONDOWN => {
                let (x_px, y_px) = mouse_coords(lparam);
                let (x, y) = ctrl.assistant_dip_from_px(x_px, y_px);
                let (w, h) = ctrl.assistant_viewport_dips();
                let vm = ctrl.state.view_model();
                if let Some(hit) =
                    app_win::assistant_layout::assistant_window_hit_test(w, h, &vm, x, y)
                {
                    ctrl.handle_assistant_hit(hit);
                }
                LRESULT(0)
            }

            WM_LBUTTONUP => {
                ctrl.assistant_drag_armed = false;
                ctrl.assistant_drag_paths.clear();
                LRESULT(0)
            }

            WM_MOUSEWHEEL => {
                let wheel_delta = ((wparam.0 >> 16) & 0xFFFF) as i16;
                let mut point = POINT {
                    x: (lparam.0 & 0xFFFF) as i16 as i32,
                    y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let _ = ScreenToClient(hwnd, &mut point);
                if wheel_delta != 0 && ctrl.state.dialog_assistant().tab == AssistantTab::Places {
                    ctrl.dispatch_action(Action::Assistant(AssistantAction::PageBrowse(
                        if wheel_delta < 0 { 1 } else { -1 },
                    )));
                }
                LRESULT(0)
            }

            WM_KEYDOWN => {
                let vk = wparam.0 as u16;
                let shift = (GetKeyState(i32::from(VK_SHIFT.0)) & (1i16 << 15)) != 0;
                if lparam.0 & (1 << 30) == 0 {
                    ctrl.handle_assistant_key(vk, shift);
                }
                LRESULT(0)
            }

            WM_NCHITTEST => {
                let mut wr = RECT::default();
                let _ = GetWindowRect(hwnd, &mut wr);
                let sx = (lparam.0 & 0xFFFF) as i16 as i32;
                let sy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let scale = (ctrl.assistant_dpi() / 96.0).max(1.0);
                let border = ((6.0 * scale).round() as i32).max(1);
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
                let mut point = POINT { x: sx, y: sy };
                let _ = ScreenToClient(hwnd, &mut point);
                let (x, y) = ctrl.assistant_dip_from_px(point.x as f32, point.y as f32);
                let (w, h) = ctrl.assistant_viewport_dips();
                let vm = ctrl.state.view_model();
                let hit = app_win::assistant_layout::assistant_window_hit_test(w, h, &vm, x, y);
                if hit.is_none() && y < 58.0 {
                    LRESULT(HTCAPTION as isize)
                } else {
                    LRESULT(HTCLIENT as isize)
                }
            }

            WM_CLOSE => {
                ctrl.dispatch_action(Action::Assistant(AssistantAction::Close));
                LRESULT(0)
            }

            WM_TIMER => {
                if wparam.0 == ASSISTANT_TIMER_ID {
                    ctrl.on_assistant_timer();
                }
                LRESULT(0)
            }

            WM_DESTROY => {
                if ctrl.assistant_anchor != 0 {
                    os_win::dialog_assistant::release_dialog(ctrl.assistant_anchor);
                }
                ctrl.assistant_hwnd = None;
                ctrl.assistant_renderer = None;
                ctrl.assistant_hover = None;
                ctrl.assistant_tracking_mouse = false;
                ctrl.assistant_visible = false;
                ctrl.assistant_anchor = 0;
                ctrl.assistant_anchor_rect = None;
                ctrl.assistant_drag_armed = false;
                ctrl.assistant_drag_paths.clear();
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                LRESULT(0)
            }

            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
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
                            if ctrl.smoke_exit_ms.is_some() && !ctrl.comparison_painted {
                                if let Some(report) =
                                    vm.compare.as_ref().and_then(|v| v.result.as_ref())
                                {
                                    ctrl.comparison_painted = true;
                                    info!(counts = ?report.counts, "Comparison frame presented");
                                }
                            }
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

                if let Some(hit) = hit_test(&layout, &vm, x, y) {
                    if ctrl.handle_history_hit(hit) {
                        let _ = UpdateWindow(hwnd);
                        return LRESULT(0);
                    }
                    if ctrl.handle_compare_hit(hit) {
                        let _ = UpdateWindow(hwnd);
                        return LRESULT(0);
                    }
                    if ctrl.handle_assistant_toolbar(hit) {
                        let _ = UpdateWindow(hwnd);
                        return LRESULT(0);
                    }
                }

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
                        if let Some(renderer) = &mut ctrl.assistant_renderer {
                            renderer.set_lang(ctrl.lang);
                        }
                        ctrl.paint_now();
                        ctrl.invalidate_assistant_view();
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
                    Some(
                        HitTarget::ToggleHistory
                        | HitTarget::HistoryClose
                        | HitTarget::HistoryCreatePoint
                        | HitTarget::HistoryRequestGc
                        | HitTarget::HistoryOpenGitActions
                        | HitTarget::HistoryGitStageAll
                        | HitTarget::HistoryGitUnstageAll
                        | HitTarget::HistoryGraphZoomOut
                        | HitTarget::HistoryGraphZoomIn
                        | HitTarget::HistoryGraphFit
                        | HitTarget::HistoryGraphFold
                        | HitTarget::HistoryGraphLocateCurrent
                        | HitTarget::HistoryTutorialOpen
                        | HitTarget::HistoryTutorialAdvance
                        | HitTarget::HistoryTutorialBack
                        | HitTarget::HistoryTutorialReset
                        | HitTarget::HistoryTutorialExit
                        | HitTarget::HistoryModeTab { .. }
                        | HitTarget::HistoryNote { .. }
                        | HitTarget::HistoryPreviewRow { .. }
                        | HitTarget::HistoryPreviewParent
                        | HitTarget::HistoryCompareWithCurrent
                        | HitTarget::HistoryReturnNow
                        | HitTarget::HistoryRestore { .. }
                        | HitTarget::HistoryTogglePin { .. }
                        | HitTarget::HistoryUndo { .. }
                        | HitTarget::HistoryMerge { .. }
                        | HitTarget::HistoryCompareStep { .. }
                        | HitTarget::HistoryCompareSwap
                        | HitTarget::HistoryCancelDialog
                        | HitTarget::HistoryConfirmRestore
                        | HitTarget::HistorySaveAs
                        | HitTarget::HistoryConfirmMerge { .. }
                        | HitTarget::HistoryConfirmGc
                        | HitTarget::HistoryToggleGcForgetLinks
                        | HitTarget::HistoryConfirmDialogAlt
                        | HitTarget::HistoryRecoveryRetry
                        | HitTarget::HistoryRecoveryAccept
                        | HitTarget::HistoryRecoveryExport,
                    ) => {}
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
                if ctrl.state.history_open() {
                    if let Some(HitTarget::HistoryPreviewRow { index }) =
                        hit_test(&layout, &vm, x, y)
                    {
                        let folder = ctrl
                            .state
                            .history()
                            .and_then(|ui| ui.preview_rows.get(index))
                            .filter(|row| row.is_dir)
                            .map(|row| row.path.clone());
                        if let Some(folder) = folder {
                            ctrl.dispatch_action(Action::HistoryOpenFolder(folder));
                        }
                    }
                }
                LRESULT(0)
            }

            // Middle-click opens folder or sidebar entry in a new tab (Muscle-Memory #5).
            WM_MBUTTONUP => {
                if ctrl.state.history_open() {
                    return LRESULT(0);
                }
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
                if ctrl.state.history_open() || ctrl.state.compare_open() {
                    return LRESULT(0);
                }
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
                if ctrl.state.history_open() || ctrl.state.compare_open() {
                    return LRESULT(0);
                }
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
                if ctrl.state.history_open() || ctrl.state.compare_open() {
                    return LRESULT(0);
                }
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
                if ctrl.state.history_open() || ctrl.state.compare_open() {
                    return LRESULT(0);
                }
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
                if ctrl.state.history_open() {
                    let (w_dip, h_dip) = ctrl.current_viewport_dips();
                    let vm = ctrl.state.view_model();
                    let layout = compute_window_layout(w_dip, h_dip, &vm);
                    if let Some((area, viewport_h, content_h)) = history_scroll_metrics(
                        w_dip,
                        h_dip,
                        layout.toolbar.bounds.bottom,
                        layout.status_bar.bounds.top,
                        &vm,
                        x,
                        y,
                    ) {
                        let step = -(wheel_delta as f32 / 120.0) * 96.0;
                        ctrl.dispatch_action(Action::HistoryScrollBy {
                            area,
                            delta_px: step,
                            viewport_height_px: viewport_h,
                            content_height_px: content_h,
                        });
                        let _ = UpdateWindow(hwnd);
                    }
                    return LRESULT(0);
                }
                if ctrl.state.compare_open() {
                    if wheel_delta != 0 {
                        ctrl.dispatch_action(Action::Compare(CompareAction::Page(
                            if wheel_delta < 0 { 1 } else { -1 },
                        )));
                    }
                    return LRESULT(0);
                }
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

                // F1 enters the virtual practice flow directly, without opening a real folder's history.
                if vk == VK_F1.0
                    && !ctrl_key
                    && !shift_key
                    && !alt_key
                    && !ctrl.state.confirming_delete()
                {
                    if lparam.0 & (1 << 30) == 0 {
                        ctrl.dispatch_action(Action::HistoryTutorialStart);
                    }
                    return LRESULT(0);
                }
                if ctrl.state.history().is_some_and(|ui| ui.tutorial.is_some()) {
                    if lparam.0 & (1 << 30) == 0 {
                        if vk == VK_ESCAPE.0 {
                            ctrl.dispatch_action(Action::HistoryTutorialExit);
                        } else if vk == VK_RETURN.0 || vk == VK_RIGHT.0 {
                            ctrl.dispatch_action(Action::HistoryTutorialAdvance);
                        } else if vk == VK_LEFT.0 {
                            ctrl.dispatch_action(Action::HistoryTutorialBack);
                        }
                    }
                    return LRESULT(0);
                }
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
                if ctrl_key && shift_key && vk == u16::from(b'H') && lparam.0 & (1 << 30) == 0 {
                    if ctrl.state.history_open() {
                        ctrl.dispatch_action(Action::CloseHistory);
                    } else {
                        ctrl.dispatch_action(Action::OpenHistory);
                    }
                    return LRESULT(0);
                }
                if ctrl.state.compare_open() {
                    if lparam.0 & (1 << 30) == 0 {
                        if vk == VK_ESCAPE.0 {
                            ctrl.dispatch_action(Action::Compare(CompareAction::Escape));
                        } else if vk == VK_UP.0 || vk == VK_DOWN.0 {
                            let Some(ui) = ctrl.state.compare() else {
                                return LRESULT(0);
                            };
                            let rows = ui.visible_rows();
                            if !rows.is_empty() {
                                let position = ui.selected_row.and_then(|selected| {
                                    rows.iter().position(|row| *row == selected)
                                });
                                let next = if vk == VK_UP.0 {
                                    position.map_or(rows.len() - 1, |p| p.saturating_sub(1))
                                } else {
                                    position.map_or(0, |p| (p + 1).min(rows.len() - 1))
                                };
                                let row = rows[next];
                                ctrl.dispatch_action(Action::Compare(CompareAction::SelectRow(
                                    row,
                                )));
                            }
                        } else if vk == VK_PRIOR.0 {
                            let has_plan = ctrl.state.compare().is_some_and(|ui| ui.plan.is_some());
                            ctrl.dispatch_action(Action::Compare(if has_plan {
                                CompareAction::PlanPage(-1)
                            } else {
                                CompareAction::Page(-1)
                            }));
                        } else if vk == VK_NEXT.0 {
                            let has_plan = ctrl.state.compare().is_some_and(|ui| ui.plan.is_some());
                            ctrl.dispatch_action(Action::Compare(if has_plan {
                                CompareAction::PlanPage(1)
                            } else {
                                CompareAction::Page(1)
                            }));
                        } else if vk == VK_BACK.0 {
                            let mut path = ctrl
                                .state
                                .compare()
                                .map(|ui| ui.output_path.clone())
                                .unwrap_or_default();
                            path.pop();
                            ctrl.dispatch_action(Action::Compare(CompareAction::SetOutput(path)));
                        }
                    }
                    return LRESULT(0);
                }
                if ctrl.state.history_open() {
                    if vk == VK_ESCAPE.0 && lparam.0 & (1 << 30) == 0 {
                        let cancel_dialog = ctrl.state.history().is_some_and(|ui| {
                            ui.has_blocking_dialog()
                                || matches!(
                                    ui.busy,
                                    Some(
                                        HistoryBusy::PlanningRestore
                                            | HistoryBusy::PlanningMerge
                                            | HistoryBusy::PlanningGc
                                    )
                                )
                        });
                        if cancel_dialog {
                            ctrl.dispatch_action(Action::HistoryCancelDialog);
                        } else {
                            ctrl.dispatch_action(Action::CloseHistory);
                        }
                    }
                    if ctrl.state.history().is_some_and(|ui| {
                        ui.mode == core_state::HistoryMode::Branches
                            && ui.tutorial.is_none()
                            && !ui.has_blocking_dialog()
                            && ui.busy.is_none()
                    }) {
                        let action = if shift_key && vk == VK_LEFT.0 {
                            Some(Action::HistoryGraphPan { dx: 72.0, dy: 0.0 })
                        } else if shift_key && vk == VK_RIGHT.0 {
                            Some(Action::HistoryGraphPan { dx: -72.0, dy: 0.0 })
                        } else if vk == VK_LEFT.0 {
                            Some(Action::HistoryGraphSelectNeighbor { delta: -1 })
                        } else if vk == VK_RIGHT.0 {
                            Some(Action::HistoryGraphSelectNeighbor { delta: 1 })
                        } else if vk == VK_UP.0 {
                            Some(Action::HistoryGraphPan { dx: 0.0, dy: 64.0 })
                        } else if vk == VK_DOWN.0 {
                            Some(Action::HistoryGraphPan { dx: 0.0, dy: -64.0 })
                        } else if vk == u16::from(b'=') || vk == 0xBB || vk == u16::from(b'+') {
                            Some(Action::HistoryGraphZoom { delta: 0.15 })
                        } else if vk == u16::from(b'-') || vk == 0xBD {
                            Some(Action::HistoryGraphZoom { delta: -0.15 })
                        } else if vk == u16::from(b'0') || vk == VK_HOME.0 {
                            Some(Action::HistoryGraphFit)
                        } else if vk == u16::from(b'F') {
                            Some(Action::HistoryGraphToggleFold)
                        } else if vk == u16::from(b'C') {
                            Some(Action::HistoryGraphLocateCurrent)
                        } else {
                            None
                        };
                        if let Some(action) = action {
                            ctrl.dispatch_action(action);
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
                if ctrl.state.history_open() {
                    return LRESULT(0);
                }
                if ctrl.state.compare_open() {
                    if let Some(ch) = char::from_u32(wparam.0 as u32) {
                        if !ch.is_control() {
                            let mut path = ctrl
                                .state
                                .compare()
                                .map(|ui| ui.output_path.clone())
                                .unwrap_or_default();
                            path.push(ch);
                            ctrl.dispatch_action(Action::Compare(CompareAction::SetOutput(path)));
                        }
                    }
                    return LRESULT(0);
                }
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
                ctrl.destroy_assistant_window();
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
