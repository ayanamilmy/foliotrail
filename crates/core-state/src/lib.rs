#![forbid(unsafe_code)]

//! Pure, deterministic UI state machine for FolioTrail (`PARITY_MATRIX.md` & `DESIGN_SYSTEM.md`).
//!
//! Hard invariants:
//! - ZERO OS dependencies (`windows`, `std::fs`, `tokio` are strictly forbidden).
//! - Every interaction bug MUST be reproducible as a pure unit test in this crate.
//! - `app-win` dispatches `Action`s and renders immutable `ViewModel` projections only.

use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use core_model::{
    natural_cmp, CloudStatus, DirectorySnapshot, EntryFlags, EntryKind, FilterSpec, SortKey,
    SortSpec, VfsPath,
};
use ui_tokens::{ChromeMetrics, RowDensity, ThemeMode};

mod history;
pub use history::{
    HistoryBranchKind, HistoryBranchView, HistoryBusy, HistoryChangeCounts, HistoryCompareSide,
    HistoryDiffKind, HistoryDiffRow, HistoryFileRow, HistoryGcPlanView, HistoryGitCommitView,
    HistoryGitSummary, HistoryMergeChoice, HistoryMergePlanView, HistoryMode, HistoryNoteKind,
    HistoryNoteView, HistoryOverview, HistoryRecoveryView, HistoryRestorePlanView,
    HistoryScrollArea, HistoryStalePreview, HistoryStorageView, HistoryTutorialState,
    HistoryTutorialStep, HistoryUiState,
};
mod dialog_assistant;
pub use dialog_assistant::{
    AssistantAction, AssistantBrowseFile, AssistantBrowseState, AssistantDialogInfo,
    AssistantDialogKind, AssistantEffect, AssistantImagePreview, AssistantPlace,
    AssistantStagedFile, AssistantTab, AssistantTempPng, DialogAssistantUiState,
    ASSISTANT_BROWSE_PAGE_SIZE,
};
mod compare;
pub use compare::{
    CompareAction, CompareBlockReason, CompareCategory, CompareCounts, CompareEffect, ComparePhase,
    ComparePlanConflictKind, ComparePlanConflictView, ComparePlanRenameView, ComparePlanView,
    CompareProgressStage, CompareProgressView, CompareResultView, CompareRowView,
    CompareSharedTarget, CompareSide, CompareUiState, CompareUnknown, COMPARE_PAGE_SIZE,
    COMPARE_PLAN_PAGE_SIZE,
};

/// Drag initiation threshold in logical pixels (DIPs).
pub const DRAG_THRESHOLD_PX: f32 = 5.0;

/// Split pane identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaneId {
    Left,
    Right,
}

impl PaneId {
    pub const fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

/// Unique tab identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TabId(pub u64);

/// Monotonic load generation token to discard stale async directory results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct LoadToken(pub u64);

/// Mouse side button identifier (triggered on button-up per AGENTS.md §4.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseSideButton {
    Back,
    Forward,
}

/// View presentation mode (`VIEW-01`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ViewMode {
    #[default]
    Details,
    Grid,
    Gallery,
}

impl ViewMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Details => Self::Grid,
            Self::Grid => Self::Gallery,
            Self::Gallery => Self::Details,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Details => "Details",
            Self::Grid => "Grid",
            Self::Gallery => "Gallery",
        }
    }
}

/// Sidebar entry category (`DESIGN_SYSTEM.md` §1.3 & `NAV-04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SidebarSection {
    Pinned,
    Drives,
    CloudAndNetwork,
}

/// Icon hint for sidebar items.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SidebarIcon {
    Home,
    Desktop,
    Documents,
    Downloads,
    Folder,
    Drive,
    RemovableDrive,
    Cloud,
    Network,
    Wsl,
    RecycleBin,
}

/// A single entry in the resizable left sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarEntry {
    pub section: SidebarSection,
    pub label: String,
    pub path: VfsPath,
    pub icon: SidebarIcon,
    pub online: bool,
    pub total_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
}

impl SidebarEntry {
    /// Returns used fraction `0.0..=1.0` for drive storage usage bars.
    pub fn usage_ratio(&self) -> Option<f32> {
        let total = self.total_bytes?;
        let free = self.free_bytes?;
        if total == 0 {
            return None;
        }
        let used = total.saturating_sub(free);
        Some((used as f64 / total as f64).clamp(0.0, 1.0) as f32)
    }
}

/// Keyboard focus target for deterministic focus restoration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusTarget {
    FileList(PaneId),
    AddressBar(PaneId),
    FilterInput(PaneId),
    InlineRename(PaneId),
    ContextMenu,
    CommandPalette,
    ModalDialog,
}

/// Deterministic pointer-driven drag state machine (zero `GetAsyncKeyState` polling).
#[derive(Debug, Clone, PartialEq)]
pub enum DragState {
    Idle,
    Pending {
        pane: PaneId,
        row: usize,
        start_x: f32,
        start_y: f32,
    },
    Active {
        source_pane: PaneId,
        entry_indices: Vec<u32>,
        paths: Vec<VfsPath>,
        current_x: f32,
        current_y: f32,
    },
}

/// Inline rename state with stem-only initial selection (`OPS-02`) and IME tracking.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineRenameState {
    pub pane: PaneId,
    pub entry_idx: u32,
    pub original_name: String,
    pub text: String,
    pub selection_start: usize,
    pub selection_end: usize,
    pub cursor_char: usize,
    pub ime_composition: String,
}

/// Editable address bar text state (`NAV-03`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressEditState {
    pub pane: PaneId,
    pub text: String,
    pub cursor_char: usize,
}

/// Clipboard operation polarity (`OPS-01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardMode {
    Copy,
    Cut,
}

/// Internal file clipboard state; cut items render at 50% opacity (`OPS-01`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileClipboard {
    pub mode: ClipboardMode,
    pub source_dir: VfsPath,
    pub paths: Vec<VfsPath>,
    pub entry_names: BTreeSet<String>,
}

/// Severity of non-blocking bottom-center Toast notification capsules (`DESIGN_SYSTEM.md` §2.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

/// Non-blocking in-window toast message (replaces legacy Win32 `MessageBox`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToastMessage {
    pub level: ToastLevel,
    pub text: String,
}

/// MotW-safe UTF-8 text preview snippet loaded asynchronously for the Preview Pane (`MED-01`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewBitmap {
    pub width: u32,
    pub height: u32,
    pub bgra: Arc<[u8]>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewSnippet {
    pub image: Option<PreviewBitmap>,
    pub path: VfsPath,
    pub text: String,
}

/// Action identifier inside the flattened context menu (`SHL-01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContextMenuCommand {
    Shell(usize),
    Open,
    OpenInNewTab,
    OpenInTerminal,
    NewFolder,
    Cut,
    Copy,
    Paste,
    Rename,
    Trash,
    CopyPath,
    TogglePreview,
    Properties,
}

/// Single row inside the flattened context menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMenuItem {
    pub command: ContextMenuCommand,
    pub label: String,
    pub shortcut: String,
    pub separator_before: bool,
    pub enabled: bool,
}

/// Flattened floating context menu state (no Win11 two-layer nesting).
#[derive(Debug, Clone, PartialEq)]
pub struct ContextMenuState {
    pub x: f32,
    pub y: f32,
    pub pane: PaneId,
    pub row: Option<usize>,
    pub items: Vec<ContextMenuItem>,
}

/// A single search result item shown in the `Ctrl+K` Global Instant Search Command Palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaletteHit {
    pub path: VfsPath,
    pub is_dir: bool,
    pub size: u64,
}

/// Global instant search command palette state (`SRCH-01`, `Ctrl+K`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandPaletteState {
    pub token: u64,
    pub query: String,
    pub backend_label: String,
    pub results: Vec<PaletteHit>,
    pub selected: usize,
    pub loading: bool,
}

/// Summary of an active background transfer job shown in the Status Bar & Transfer Capsule.
#[derive(Debug, Clone, PartialEq)]
pub struct TransferJobSummary {
    pub id: u64,
    pub title: String,
    pub subtitle: String,
    pub progress: f32,
    pub bytes_per_sec: u64,
    pub paused: bool,
}

/// State of a single directory tab.
#[derive(Debug, Clone)]
pub struct TabState {
    pub id: TabId,
    pub title: String,
    pub path: VfsPath,
    pub back_stack: Vec<VfsPath>,
    pub forward_stack: Vec<VfsPath>,
    pub snapshot: Arc<DirectorySnapshot>,
    pub view_indices: Vec<u32>,
    pub sort: SortSpec,
    pub filter: FilterSpec,
    pub loading: bool,
    pub load_token: LoadToken,
    pub error: Option<String>,
    pub focus_row: Option<usize>,
    pub anchor_row: Option<usize>,
    /// Selected entry indices into `snapshot` (stable across sort/filter changes).
    pub selected_entries: BTreeSet<u32>,
    pub scroll_offset_px: f32,
    pub volume_free_bytes: Option<u64>,
    pub volume_total_bytes: Option<u64>,
    /// Asynchronously aggregated real folder sizes keyed by folder name (`VIEW-03`).
    pub folder_sizes: HashMap<String, u64>,
}

impl TabState {
    fn new(id: TabId, path: VfsPath, load_token: LoadToken) -> Self {
        let title = tab_title_for(&path);
        let snapshot = Arc::new(DirectorySnapshot::empty(path.clone()));
        Self {
            id,
            title,
            path,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            snapshot,
            view_indices: Vec::new(),
            sort: SortSpec::default(),
            filter: FilterSpec::default(),
            loading: true,
            load_token,
            error: None,
            focus_row: None,
            anchor_row: None,
            selected_entries: BTreeSet::new(),
            scroll_offset_px: 0.0,
            volume_free_bytes: None,
            volume_total_bytes: None,
            folder_sizes: HashMap::new(),
        }
    }

    fn recompute_view(&mut self, name_cmp: fn(&str, &str) -> Ordering) {
        let focused_entry = self
            .focus_row
            .and_then(|r| self.view_indices.get(r).copied());

        self.view_indices = self
            .snapshot
            .compute_view(&self.filter, &self.sort, name_cmp);

        if self.view_indices.is_empty() {
            self.focus_row = None;
            self.anchor_row = None;
            self.scroll_offset_px = 0.0;
        } else if let Some(entry_idx) = focused_entry {
            self.focus_row = self
                .view_indices
                .iter()
                .position(|&idx| idx == entry_idx)
                .or(Some(0));
        } else {
            self.focus_row = Some(0);
        }
    }
}

/// State of a single split pane (holds one or more tabs).
#[derive(Debug, Clone)]
pub struct PaneState {
    pub id: PaneId,
    pub tabs: Vec<TabState>,
    pub active_tab: usize,
}

impl PaneState {
    pub fn active(&self) -> Option<&TabState> {
        self.tabs.get(self.active_tab)
    }

    pub fn active_mut(&mut self) -> Option<&mut TabState> {
        self.tabs.get_mut(self.active_tab)
    }
}

/// Input actions dispatched by `app-win` or async VFS completions.
#[derive(Debug, Clone)]
pub enum Action {
    ActivatePane(PaneId),
    ToggleDualPane,
    ToggleSidebar,
    ResizeSidebar(f32),
    SetSidebarEntries(Vec<SidebarEntry>),
    TogglePreviewPane,
    ToggleQuickPreview,
    ToggleTheme,
    SetTheme(ThemeMode),
    CycleDensity,
    SetDensity(RowDensity),
    CycleViewMode,
    SetViewMode(ViewMode),
    NewTab {
        pane: PaneId,
        path: VfsPath,
    },
    CloseTab {
        pane: PaneId,
        tab_id: TabId,
    },
    ReopenClosedTab,
    SelectTab {
        pane: PaneId,
        tab_id: TabId,
    },
    Navigate {
        pane: PaneId,
        path: VfsPath,
    },
    GoBack(PaneId),
    GoForward(PaneId),
    GoUp(PaneId),
    RefreshOrStop(PaneId),
    Refresh(PaneId),
    MouseSideButtonUp {
        pane: PaneId,
        button: MouseSideButton,
    },
    SnapshotLoaded {
        pane: PaneId,
        tab_id: TabId,
        token: LoadToken,
        snapshot: Arc<DirectorySnapshot>,
        volume_free_bytes: Option<u64>,
        volume_total_bytes: Option<u64>,
    },
    SnapshotFailed {
        pane: PaneId,
        tab_id: TabId,
        token: LoadToken,
        error: String,
    },
    ClickRow {
        pane: PaneId,
        row: usize,
        ctrl: bool,
        shift: bool,
    },
    DoubleClickRow {
        pane: PaneId,
        row: usize,
    },
    MiddleClickRow {
        pane: PaneId,
        row: usize,
    },
    ActivateFocusedRow(PaneId),
    MoveFocus {
        pane: PaneId,
        delta: isize,
        extend_selection: bool,
    },
    SelectAll(PaneId),
    CopySelection(PaneId),
    CutSelection(PaneId),
    PasteIntoPane(PaneId),
    ClearCutClipboard,
    TrashSelection(PaneId),
    PermanentDeleteSelection(PaneId),
    ConfirmPermanentDelete(PaneId),
    CreateNewFolder(PaneId),
    RequestUndo,
    RequestRedo,
    OpenHistory,
    CloseHistory,
    HistoryOverviewLoaded(Box<HistoryOverview>),
    HistoryGitProbeFinished {
        summary: Option<Box<HistoryGitSummary>>,
        error: Option<String>,
    },
    HistoryLoadFailed(String),
    SetHistoryMode(HistoryMode),
    HistorySelectNote(u64),
    HistoryPreviewLoaded {
        snapshot_id: u64,
        folder: String,
        token: u64,
        rows: Vec<HistoryFileRow>,
        total_files: u64,
        total_bytes: u64,
    },
    HistoryPreviewFailed {
        token: u64,
        message: String,
    },
    HistoryOpenFolder(String),
    HistoryPreviewParent,
    HistoryCompareWithCurrent,
    HistoryCompareStep {
        side: HistoryCompareSide,
        delta: i32,
    },
    HistoryCompareSwap,
    HistoryCompareLoaded {
        token: u64,
        from: u64,
        to: u64,
        rows: Vec<HistoryDiffRow>,
        counts: HistoryChangeCounts,
    },
    HistoryCompareFailed {
        token: u64,
        message: String,
    },
    HistoryRequestRestore {
        target: u64,
    },
    HistoryRequestRestorePath {
        target: u64,
        path: String,
    },
    HistoryTogglePin {
        snapshot_id: u64,
    },
    HistoryReturnToNow,
    HistoryOpenGitActions,
    HistoryGitStageAll,
    HistoryGitUnstageAll,
    HistoryGraphZoom {
        delta: f32,
    },
    HistoryGraphPan {
        dx: f32,
        dy: f32,
    },
    HistoryGraphFit,
    HistoryGraphToggleFold,
    HistoryGraphLocateCurrent,
    HistoryGraphSelectNeighbor {
        delta: i64,
    },
    HistoryTutorialStart,
    HistoryTutorialAdvance,
    HistoryTutorialBack,
    HistoryTutorialReset,
    HistoryTutorialExit,
    HistoryPinStateUpdated {
        snapshot_id: u64,
        pinned: bool,
    },
    HistoryRestorePlanReady(Box<HistoryRestorePlanView>),
    HistoryConfirmRestore,
    HistorySaveAs,
    HistoryRequestUndo {
        target: u64,
    },
    HistoryRequestCreatePoint,
    HistoryRequestMerge {
        other: u64,
    },
    HistoryMergePlanReady(Box<HistoryMergePlanView>),
    HistoryConfirmMerge {
        policy: HistoryMergeChoice,
    },
    HistoryRequestGc,
    HistoryToggleGcForgetLinks,
    HistoryGcPlanReady(Box<HistoryGcPlanView>),
    HistoryConfirmGc,
    HistoryCancelDialog,
    HistoryPreviewFolderTyped(char),
    HistoryOperationFinished {
        level: ToastLevel,
        message: String,
    },
    HistoryStalePreview(Box<HistoryStalePreview>),
    HistoryRecoveryViewLoaded(Box<HistoryRecoveryView>),
    HistoryRecoveryRetry,
    HistoryRecoveryAccept,
    HistoryRecoveryExport,
    HistoryScrollBy {
        area: HistoryScrollArea,
        delta_px: f32,
        viewport_height_px: f32,
        content_height_px: f32,
    },
    OpenProperties(PaneId),
    SetPreviewSnippet(Option<PreviewSnippet>),
    ShellCommands {
        path: VfsPath,
        entries: Vec<(String, String)>,
    },
    ShowToast {
        level: ToastLevel,
        text: String,
    },
    DismissToast,
    UpsertTransferJob(TransferJobSummary),
    RemoveTransferJob(u64),
    SetSort {
        pane: PaneId,
        key: SortKey,
    },
    ToggleFoldersFirst(PaneId),
    SetFilterQuery {
        pane: PaneId,
        query: String,
    },
    ToggleShowHidden(PaneId),
    ScrollBy {
        pane: PaneId,
        delta_px: f32,
        viewport_height_px: f32,
        content_height_px: f32,
    },
    ScrollTo {
        pane: PaneId,
        offset_px: f32,
        viewport_height_px: f32,
        content_height_px: f32,
    },
    EnsureFocusVisible {
        pane: PaneId,
        viewport_height_px: f32,
        row_height_px: f32,
    },
    PointerDown {
        pane: PaneId,
        row: usize,
        x: f32,
        y: f32,
    },
    PointerMove {
        x: f32,
        y: f32,
    },
    PointerUp,
    DropOnPane(PaneId),
    ImportFiles {
        pane: PaneId,
        destination: VfsPath,
        paths: Vec<VfsPath>,
    },
    StartInlineRename(PaneId),
    EditRename(Option<char>),
    UpdateRenameText {
        text: String,
        cursor_char: usize,
    },
    SetImeComposition(String),
    CommitInlineRename,
    ChainInlineRename {
        forward: bool,
    },
    CancelInlineRename,
    BeginAddressEdit(PaneId),
    UpdateAddressText {
        text: String,
        cursor_char: usize,
    },
    CommitAddressEdit,
    CancelAddressEdit,
    FocusFilterInput(PaneId),
    OpenContextMenu {
        x: f32,
        y: f32,
        pane: PaneId,
        row: Option<usize>,
    },
    InvokeContextMenuCommand(ContextMenuCommand),
    DismissContextMenu,
    SetTransferJobs(Vec<TransferJobSummary>),
    ToggleTransferDrawer,
    OpenCommandPalette {
        backend_label: String,
    },
    UpdatePaletteQuery(String),
    SetPaletteResults {
        token: u64,
        backend_label: String,
        results: Vec<PaletteHit>,
    },
    MovePaletteSelection(isize),
    CommitPaletteSelection,
    DismissCommandPalette,
    FolderSizeComputed {
        pane: PaneId,
        tab_id: TabId,
        dir_path: VfsPath,
        folder_name: String,
        size_bytes: u64,
    },
    OpenModal,
    DismissModal,
    /// Dual-pane compare / merge sheet actions (routed in `compare.rs`).
    Compare(CompareAction),
    /// File-dialog assistant panel actions (routed in `dialog_assistant.rs`).
    Assistant(AssistantAction),
}

/// Side-effect commands returned by `AppState::dispatch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    LoadDirectory {
        pane: PaneId,
        tab_id: TabId,
        token: LoadToken,
        path: VfsPath,
    },
    CancelLoad {
        pane: PaneId,
        tab_id: TabId,
    },
    OpenFile {
        path: VfsPath,
    },
    LaunchTerminal {
        shell: String,
        cwd: VfsPath,
    },
    RequestRename {
        pane: PaneId,
        from: VfsPath,
        new_name: String,
    },
    CopyItems {
        sources: Vec<VfsPath>,
        dest_dir: VfsPath,
    },
    MoveItems {
        sources: Vec<VfsPath>,
        dest_dir: VfsPath,
    },
    TrashItems {
        pane: PaneId,
        paths: Vec<VfsPath>,
    },
    PermanentDeleteItems {
        pane: PaneId,
        paths: Vec<VfsPath>,
    },
    CreateNewFolder {
        pane: PaneId,
        parent: VfsPath,
    },
    UndoLastOp,
    RedoLastOp,
    OpenProperties {
        path: VfsPath,
    },
    RunShellVerb {
        path: VfsPath,
        verb: String,
    },
    LoadPreviewText {
        path: VfsPath,
    },
    RunGlobalSearch {
        token: u64,
        root: Option<VfsPath>,
        query: String,
    },
    CopyPathToClipboard {
        path: VfsPath,
    },
    StartOleDrag {
        source_pane: PaneId,
        paths: Vec<VfsPath>,
    },
    HistoryLoadOverview,
    HistoryGitProbe,
    HistoryGitStageAll,
    HistoryGitUnstageAll,
    HistoryLoadPreview {
        snapshot_id: u64,
        folder: String,
        token: u64,
    },
    HistoryLoadCompare {
        token: u64,
        from: u64,
        to: u64,
    },
    HistoryPlanRestore {
        target: u64,
    },
    HistoryPlanRestorePath {
        target: u64,
        path: String,
    },
    HistoryTogglePin {
        snapshot_id: u64,
        pinned: bool,
    },
    HistoryRestore {
        target: u64,
        plan_token: String,
    },
    HistorySaveAs {
        target: u64,
    },
    HistoryCreateRestorePoint,
    HistoryPlanMerge {
        other: u64,
    },
    HistoryMerge {
        other: u64,
        policy: HistoryMergeChoice,
        plan_token: String,
    },
    HistoryPlanGc {
        forget_undo_links: bool,
    },
    HistoryGc {
        forget_undo_links: bool,
    },
    HistoryRetryRecovery,
    HistoryAcceptRecovery,
    HistoryExportRecovery,
    /// Compare / merge background jobs and cancellation.
    Compare(CompareEffect),
    /// File-dialog assistant background jobs and clipboard/image effects.
    Assistant(AssistantEffect),
    SyncNativeTheme(ThemeMode),
    InvalidateUi,
}

/// Root deterministic application state.
pub struct AppState {
    pub left: PaneState,
    pub right: PaneState,
    pub active_pane: PaneId,
    pub dual_pane: bool,
    pub theme: ThemeMode,
    pub density: RowDensity,
    pub view_mode: ViewMode,
    pub sidebar_visible: bool,
    pub sidebar_width: f32,
    pub sidebar_entries: Vec<SidebarEntry>,
    pub preview_pane_open: bool,
    pub quick_preview_open: bool,
    pub focus: FocusTarget,
    pub drag: DragState,
    pub inline_rename: Option<InlineRenameState>,
    pub address_edit: Option<AddressEditState>,
    pub clipboard: Option<FileClipboard>,
    pub preview_snippet: Option<PreviewSnippet>,
    pub toast: Option<ToastMessage>,
    pub context_menu: Option<ContextMenuState>,
    pub command_palette: Option<CommandPaletteState>,
    pub transfer_jobs: Vec<TransferJobSummary>,
    pub transfer_drawer_open: bool,
    pub history: Option<HistoryUiState>,
    pub compare: Option<CompareUiState>,
    pub dialog_assistant: DialogAssistantUiState,
    shell_commands: Vec<(VfsPath, String)>,
    pending_delete: Option<(PaneId, Vec<VfsPath>)>,
    closed_tabs: Vec<(PaneId, VfsPath)>,
    next_tab_id: u64,
    next_load_token: u64,
    next_search_token: u64,
    name_cmp: fn(&str, &str) -> Ordering,
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppState")
            .field("active_pane", &self.active_pane)
            .field("dual_pane", &self.dual_pane)
            .field("theme", &self.theme)
            .field("density", &self.density)
            .field("view_mode", &self.view_mode)
            .field("sidebar_visible", &self.sidebar_visible)
            .field("preview_pane_open", &self.preview_pane_open)
            .field("focus", &self.focus)
            .finish()
    }
}

impl AppState {
    /// Creates a dual-pane `AppState` and returns initial load effects for both panes.
    pub fn new(
        left_start: VfsPath,
        right_start: VfsPath,
        name_cmp: Option<fn(&str, &str) -> Ordering>,
    ) -> (Self, Vec<Effect>) {
        let left_tab = TabState::new(TabId(1), left_start.clone(), LoadToken(1));
        let right_tab = TabState::new(TabId(2), right_start.clone(), LoadToken(2));

        let state = Self {
            left: PaneState {
                id: PaneId::Left,
                tabs: vec![left_tab],
                active_tab: 0,
            },
            right: PaneState {
                id: PaneId::Right,
                tabs: vec![right_tab],
                active_tab: 0,
            },
            active_pane: PaneId::Left,
            dual_pane: true,
            theme: ThemeMode::Dark,
            density: RowDensity::Default,
            view_mode: ViewMode::Details,
            sidebar_visible: true,
            sidebar_width: ChromeMetrics::SIDEBAR_DEFAULT_WIDTH,
            sidebar_entries: Vec::new(),
            preview_pane_open: false,
            quick_preview_open: false,
            focus: FocusTarget::FileList(PaneId::Left),
            drag: DragState::Idle,
            inline_rename: None,
            address_edit: None,
            clipboard: None,
            preview_snippet: None,
            toast: None,
            context_menu: None,
            command_palette: None,
            transfer_jobs: Vec::new(),
            transfer_drawer_open: false,
            history: None,
            compare: None,
            dialog_assistant: DialogAssistantUiState::default(),
            shell_commands: Vec::new(),
            pending_delete: None,
            closed_tabs: Vec::new(),
            next_tab_id: 3,
            next_load_token: 3,
            next_search_token: 1,
            name_cmp: name_cmp.unwrap_or(natural_cmp),
        };

        let effects = vec![
            Effect::LoadDirectory {
                pane: PaneId::Left,
                tab_id: TabId(1),
                token: LoadToken(1),
                path: left_start,
            },
            Effect::LoadDirectory {
                pane: PaneId::Right,
                tab_id: TabId(2),
                token: LoadToken(2),
                path: right_start,
            },
            Effect::SyncNativeTheme(ThemeMode::Dark),
            Effect::InvalidateUi,
        ];

        (state, effects)
    }

    pub fn menu_path(&self) -> Option<VfsPath> {
        let m = self.context_menu.as_ref()?;
        let tab = self.pane(m.pane).active()?;
        let idx = *tab.view_indices.get(m.row?)?;
        Some(tab.path.join(tab.snapshot.name(idx)))
    }

    pub fn confirming_delete(&self) -> bool {
        self.pending_delete.is_some()
    }

    pub fn pane(&self, id: PaneId) -> &PaneState {
        match id {
            PaneId::Left => &self.left,
            PaneId::Right => &self.right,
        }
    }

    pub fn pane_mut(&mut self, id: PaneId) -> &mut PaneState {
        match id {
            PaneId::Left => &mut self.left,
            PaneId::Right => &mut self.right,
        }
    }

    fn alloc_tab_id(&mut self) -> TabId {
        let id = TabId(self.next_tab_id);
        self.next_tab_id = self.next_tab_id.saturating_add(1);
        id
    }

    fn alloc_load_token(&mut self) -> LoadToken {
        let token = LoadToken(self.next_load_token);
        self.next_load_token = self.next_load_token.saturating_add(1);
        token
    }

    /// Pure deterministic transition function.
    pub fn dispatch(&mut self, action: Action) -> Vec<Effect> {
        if matches!(action, Action::Compare(_)) {
            return self.dispatch_compare_action(action);
        }
        if matches!(action, Action::Assistant(_)) {
            return self.dispatch_assistant_action(action);
        }
        if history::is_history_action(&action) {
            return self.dispatch_history_action(action);
        }
        let mut effects = Vec::new();
        let cmp = self.name_cmp;
        let pending = self.pending_delete.take();
        if pending.is_some() {
            self.toast = None;
            effects.push(Effect::InvalidateUi);
        }
        match action {
            Action::ActivatePane(pane) => {
                self.clear_transient_overlays();
                if self.active_pane != pane || self.focus != FocusTarget::FileList(pane) {
                    self.active_pane = pane;
                    self.focus = FocusTarget::FileList(pane);
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::ToggleDualPane => {
                self.dual_pane = !self.dual_pane;
                if !self.dual_pane && self.active_pane == PaneId::Right {
                    self.active_pane = PaneId::Left;
                    self.focus = FocusTarget::FileList(PaneId::Left);
                }
                effects.push(Effect::InvalidateUi);
            }

            Action::ToggleSidebar => {
                self.sidebar_visible = !self.sidebar_visible;
                effects.push(Effect::InvalidateUi);
            }

            Action::ResizeSidebar(width) => {
                self.sidebar_width = width.clamp(
                    ChromeMetrics::SIDEBAR_MIN_WIDTH,
                    ChromeMetrics::SIDEBAR_MAX_WIDTH,
                );
                effects.push(Effect::InvalidateUi);
            }

            Action::SetSidebarEntries(entries) => {
                self.sidebar_entries = entries;
                effects.push(Effect::InvalidateUi);
            }

            Action::TogglePreviewPane => {
                self.preview_pane_open = !self.preview_pane_open;
                effects.push(Effect::InvalidateUi);
            }

            Action::ToggleQuickPreview => {
                self.quick_preview_open = !self.quick_preview_open;
                self.preview_pane_open = self.quick_preview_open;
                effects.push(Effect::InvalidateUi);
            }

            Action::ToggleTheme => {
                self.theme = self.theme.toggled();
                effects.push(Effect::SyncNativeTheme(self.theme));
                effects.push(Effect::InvalidateUi);
            }

            Action::SetTheme(mode) => {
                if self.theme != mode {
                    self.theme = mode;
                    effects.push(Effect::SyncNativeTheme(self.theme));
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::CycleDensity => {
                self.density = self.density.next();
                effects.push(Effect::InvalidateUi);
            }

            Action::SetDensity(density) => {
                self.density = density;
                effects.push(Effect::InvalidateUi);
            }

            Action::CycleViewMode => {
                self.view_mode = self.view_mode.next();
                effects.push(Effect::InvalidateUi);
            }

            Action::SetViewMode(mode) => {
                self.view_mode = mode;
                effects.push(Effect::InvalidateUi);
            }

            Action::NewTab { pane, path } => {
                self.clear_transient_overlays();
                let tab_id = self.alloc_tab_id();
                let token = self.alloc_load_token();
                let tab = TabState::new(tab_id, path.clone(), token);
                let p = self.pane_mut(pane);
                p.tabs.push(tab);
                p.active_tab = p.tabs.len().saturating_sub(1);
                self.active_pane = pane;
                self.focus = FocusTarget::FileList(pane);
                effects.push(Effect::LoadDirectory {
                    pane,
                    tab_id,
                    token,
                    path,
                });
                effects.push(Effect::InvalidateUi);
            }

            Action::CloseTab { pane, tab_id } => {
                let p = self.pane_mut(pane);
                if p.tabs.len() <= 1 {
                    return effects;
                }
                if let Some(pos) = p.tabs.iter().position(|t| t.id == tab_id) {
                    let removed = p.tabs.remove(pos);
                    self.closed_tabs.push((pane, removed.path));
                    let p = self.pane_mut(pane);
                    if p.active_tab >= p.tabs.len() {
                        p.active_tab = p.tabs.len().saturating_sub(1);
                    }
                    effects.push(Effect::CancelLoad { pane, tab_id });
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::ReopenClosedTab => {
                if let Some((pane, path)) = self.closed_tabs.pop() {
                    return self.dispatch(Action::NewTab { pane, path });
                }
            }

            Action::SelectTab { pane, tab_id } => {
                self.clear_transient_overlays();
                let p = self.pane_mut(pane);
                if let Some(pos) = p.tabs.iter().position(|t| t.id == tab_id) {
                    p.active_tab = pos;
                    self.active_pane = pane;
                    self.focus = FocusTarget::FileList(pane);
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::Navigate { pane, path } => {
                self.clear_transient_overlays();
                let token = self.alloc_load_token();
                if let Some(tab) = self.pane_mut(pane).active_mut() {
                    if tab.path != path {
                        tab.back_stack.push(tab.path.clone());
                        tab.forward_stack.clear();
                    }
                    let tab_id = tab.id;
                    begin_tab_load(tab, path.clone(), token);
                    self.active_pane = pane;
                    self.focus = FocusTarget::FileList(pane);
                    effects.push(Effect::CancelLoad { pane, tab_id });
                    effects.push(Effect::LoadDirectory {
                        pane,
                        tab_id,
                        token,
                        path,
                    });
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::GoBack(pane) => {
                self.navigate_history(pane, true, &mut effects);
            }

            Action::GoForward(pane) => {
                self.navigate_history(pane, false, &mut effects);
            }

            Action::MouseSideButtonUp { pane, button } => match button {
                MouseSideButton::Back => self.navigate_history(pane, true, &mut effects),
                MouseSideButton::Forward => self.navigate_history(pane, false, &mut effects),
            },

            Action::GoUp(pane) => {
                let target = self.pane(pane).active().and_then(|t| {
                    t.path.parent().or_else(|| {
                        if t.path.is_virtual() {
                            None
                        } else {
                            Some(VfsPath::volumes_root())
                        }
                    })
                });
                if let Some(parent_path) = target {
                    return self.dispatch(Action::Navigate {
                        pane,
                        path: parent_path,
                    });
                }
            }

            Action::RefreshOrStop(pane) => {
                let is_loading = self.pane(pane).active().is_some_and(|t| t.loading);
                if is_loading {
                    let next_token = self.alloc_load_token();
                    if let Some(tab) = self.pane_mut(pane).active_mut() {
                        let tab_id = tab.id;
                        tab.loading = false;
                        tab.load_token = next_token;
                        effects.push(Effect::CancelLoad { pane, tab_id });
                        effects.push(Effect::InvalidateUi);
                    }
                } else {
                    return self.dispatch(Action::Refresh(pane));
                }
            }

            Action::Refresh(pane) => {
                let token = self.alloc_load_token();
                if let Some(tab) = self.pane_mut(pane).active_mut() {
                    let tab_id = tab.id;
                    let path = tab.path.clone();
                    tab.loading = true;
                    tab.load_token = token;
                    tab.error = None;
                    effects.push(Effect::CancelLoad { pane, tab_id });
                    effects.push(Effect::LoadDirectory {
                        pane,
                        tab_id,
                        token,
                        path,
                    });
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::SnapshotLoaded {
                pane,
                tab_id,
                token,
                snapshot,
                volume_free_bytes,
                volume_total_bytes,
            } => {
                if let Some(tab) = self.pane_mut(pane).tabs.iter_mut().find(|t| t.id == tab_id) {
                    if tab.load_token != token {
                        return effects;
                    }
                    let same_dir = tab.snapshot.path() == snapshot.path();
                    tab.snapshot = snapshot;
                    tab.loading = false;
                    tab.error = None;
                    tab.volume_free_bytes = volume_free_bytes;
                    tab.volume_total_bytes = volume_total_bytes;
                    if !same_dir {
                        tab.selected_entries.clear();
                        tab.folder_sizes.clear();
                        tab.focus_row = None;
                        tab.anchor_row = None;
                        tab.scroll_offset_px = 0.0;
                    } else {
                        let max_len = u32::try_from(tab.snapshot.len()).unwrap_or(u32::MAX);
                        tab.selected_entries.retain(|&idx| idx < max_len);
                    }
                    tab.recompute_view(cmp);
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::SnapshotFailed {
                pane,
                tab_id,
                token,
                error,
            } => {
                if let Some(tab) = self.pane_mut(pane).tabs.iter_mut().find(|t| t.id == tab_id) {
                    if tab.load_token != token {
                        return effects;
                    }
                    tab.loading = false;
                    tab.error = Some(error);
                    tab.snapshot = Arc::new(DirectorySnapshot::empty(tab.path.clone()));
                    tab.view_indices.clear();
                    tab.selected_entries.clear();
                    tab.focus_row = None;
                    tab.anchor_row = None;
                    tab.folder_sizes.clear();
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::ClickRow {
                pane,
                row,
                ctrl,
                shift,
            } => {
                self.clear_transient_overlays();
                self.active_pane = pane;
                self.focus = FocusTarget::FileList(pane);
                if let Some(tab) = self.pane_mut(pane).active_mut() {
                    if let Some(&entry_idx) = tab.view_indices.get(row) {
                        if shift {
                            let anchor = tab.anchor_row.unwrap_or(row);
                            let (lo, hi) = if anchor <= row {
                                (anchor, row)
                            } else {
                                (row, anchor)
                            };
                            if !ctrl {
                                tab.selected_entries.clear();
                            }
                            for r in lo..=hi {
                                if let Some(&idx) = tab.view_indices.get(r) {
                                    tab.selected_entries.insert(idx);
                                }
                            }
                            tab.focus_row = Some(row);
                        } else if ctrl {
                            if !tab.selected_entries.remove(&entry_idx) {
                                tab.selected_entries.insert(entry_idx);
                            }
                            tab.focus_row = Some(row);
                            tab.anchor_row = Some(row);
                        } else {
                            tab.selected_entries.clear();
                            tab.selected_entries.insert(entry_idx);
                            tab.focus_row = Some(row);
                            tab.anchor_row = Some(row);
                        }
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }

            Action::DoubleClickRow { pane, row } => {
                return self.activate_row(pane, row);
            }

            Action::MiddleClickRow { pane, row } => {
                let target = self.pane(pane).active().and_then(|tab| {
                    let &entry_idx = tab.view_indices.get(row)?;
                    let kind = tab.snapshot.kind(entry_idx);
                    if !kind.is_dir_like() {
                        return None;
                    }
                    let name = tab.snapshot.name(entry_idx);
                    if kind == EntryKind::Volume {
                        Some(VfsPath::from_raw(name))
                    } else {
                        Some(tab.path.join(name))
                    }
                });
                if let Some(path) = target {
                    return self.dispatch(Action::NewTab { pane, path });
                }
            }

            Action::ActivateFocusedRow(pane) => {
                if let Some(row) = self.pane(pane).active().and_then(|t| t.focus_row) {
                    return self.activate_row(pane, row);
                }
            }

            Action::MoveFocus {
                pane,
                delta,
                extend_selection,
            } => {
                self.active_pane = pane;
                self.focus = FocusTarget::FileList(pane);
                if let Some(tab) = self.pane_mut(pane).active_mut() {
                    let count = tab.view_indices.len();
                    if count == 0 {
                        return effects;
                    }
                    let current = tab.focus_row.unwrap_or(0) as isize;
                    let next = (current + delta).clamp(0, (count - 1) as isize) as usize;
                    if extend_selection {
                        let anchor = tab.anchor_row.unwrap_or(current.max(0) as usize);
                        tab.anchor_row = Some(anchor);
                        tab.selected_entries.clear();
                        let (lo, hi) = if anchor <= next {
                            (anchor, next)
                        } else {
                            (next, anchor)
                        };
                        for r in lo..=hi {
                            if let Some(&idx) = tab.view_indices.get(r) {
                                tab.selected_entries.insert(idx);
                            }
                        }
                    } else {
                        tab.selected_entries.clear();
                        if let Some(&idx) = tab.view_indices.get(next) {
                            tab.selected_entries.insert(idx);
                        }
                        tab.anchor_row = Some(next);
                    }
                    tab.focus_row = Some(next);
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::SelectAll(pane) => {
                self.active_pane = pane;
                self.focus = FocusTarget::FileList(pane);
                if let Some(tab) = self.pane_mut(pane).active_mut() {
                    tab.selected_entries.clear();
                    for &idx in &tab.view_indices {
                        tab.selected_entries.insert(idx);
                    }
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::CopySelection(pane) => {
                if let Some(cb) = self.build_clipboard(pane, ClipboardMode::Copy) {
                    let count = cb.paths.len();
                    self.clipboard = Some(cb);
                    self.toast = Some(ToastMessage {
                        level: ToastLevel::Info,
                        text: format!("Copied {count} item(s) to clipboard"),
                    });
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::CutSelection(pane) => {
                if let Some(cb) = self.build_clipboard(pane, ClipboardMode::Cut) {
                    let count = cb.paths.len();
                    self.clipboard = Some(cb);
                    self.toast = Some(ToastMessage {
                        level: ToastLevel::Info,
                        text: format!("Cut {count} item(s) — press Esc to cancel"),
                    });
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::PasteIntoPane(pane) => {
                let dest_dir = self
                    .pane(pane)
                    .active()
                    .filter(|t| !t.path.is_virtual())
                    .map(|t| t.path.clone());
                if let (Some(dest_dir), Some(cb)) = (dest_dir, self.clipboard.clone()) {
                    if !cb.paths.is_empty() {
                        match cb.mode {
                            ClipboardMode::Copy => {
                                effects.push(Effect::CopyItems {
                                    sources: cb.paths,
                                    dest_dir,
                                });
                            }
                            ClipboardMode::Cut => {
                                self.clipboard = None;
                                effects.push(Effect::MoveItems {
                                    sources: cb.paths,
                                    dest_dir,
                                });
                            }
                        }
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }

            Action::ClearCutClipboard => {
                if self
                    .clipboard
                    .as_ref()
                    .is_some_and(|c| c.mode == ClipboardMode::Cut)
                {
                    self.clipboard = None;
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::TrashSelection(pane) => {
                let paths = self.selected_paths(pane);
                if !paths.is_empty() {
                    effects.push(Effect::TrashItems { pane, paths });
                }
            }

            Action::PermanentDeleteSelection(pane) => {
                let paths = self.selected_paths(pane);
                if !paths.is_empty() {
                    self.toast=Some(ToastMessage{level:ToastLevel::Warning,text:format!("Permanently delete {} item(s)? Ctrl+Shift+Enter confirms · Esc cancels", paths.len())});
                    self.pending_delete = Some((pane, paths));
                    effects.push(Effect::InvalidateUi);
                }
            }
            Action::ConfirmPermanentDelete(pane) => {
                if let Some((original, paths)) = pending {
                    if pane == original
                        && self.active_pane == pane
                        && paths == self.selected_paths(pane)
                    {
                        effects.push(Effect::PermanentDeleteItems { pane, paths });
                    }
                }
            }

            Action::CreateNewFolder(pane) => {
                if let Some(tab) = self.pane(pane).active() {
                    if !tab.path.is_virtual() {
                        effects.push(Effect::CreateNewFolder {
                            pane,
                            parent: tab.path.clone(),
                        });
                    }
                }
            }

            Action::RequestUndo => {
                effects.push(Effect::UndoLastOp);
            }

            Action::RequestRedo => {
                effects.push(Effect::RedoLastOp);
            }

            Action::OpenProperties(pane) => {
                if let Some(path) = self.focused_path(pane) {
                    effects.push(Effect::OpenProperties { path });
                }
            }

            Action::SetPreviewSnippet(snippet) => {
                self.preview_snippet = snippet;
                effects.push(Effect::InvalidateUi);
            }

            Action::ShowToast { level, text } => {
                self.toast = Some(ToastMessage { level, text });
                effects.push(Effect::InvalidateUi);
            }

            Action::DismissToast => {
                if self.toast.take().is_some() {
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::UpsertTransferJob(job) => {
                if let Some(existing) = self.transfer_jobs.iter_mut().find(|j| j.id == job.id) {
                    let paused = existing.paused;
                    *existing = job;
                    existing.paused = paused;
                } else {
                    self.transfer_jobs.push(job);
                }
                effects.push(Effect::InvalidateUi);
            }

            Action::RemoveTransferJob(job_id) => {
                self.transfer_jobs.retain(|j| j.id != job_id);
                if self.transfer_jobs.is_empty() {
                    self.transfer_drawer_open = false;
                }
                effects.push(Effect::InvalidateUi);
            }

            Action::SetSort { pane, key } => {
                if let Some(tab) = self.pane_mut(pane).active_mut() {
                    if tab.sort.key == key {
                        tab.sort.direction = tab.sort.direction.toggled();
                    } else {
                        tab.sort.key = key;
                        tab.sort.direction = core_model::SortDirection::Ascending;
                    }
                    tab.recompute_view(cmp);
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::ToggleFoldersFirst(pane) => {
                if let Some(tab) = self.pane_mut(pane).active_mut() {
                    tab.sort.folders_first = !tab.sort.folders_first;
                    tab.recompute_view(cmp);
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::SetFilterQuery { pane, query } => {
                if let Some(tab) = self.pane_mut(pane).active_mut() {
                    if tab.filter.query != query {
                        tab.filter.query = query;
                        tab.scroll_offset_px = 0.0;
                        tab.recompute_view(cmp);
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }

            Action::ToggleShowHidden(pane) => {
                if let Some(tab) = self.pane_mut(pane).active_mut() {
                    tab.filter.show_hidden = !tab.filter.show_hidden;
                    tab.recompute_view(cmp);
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::ScrollBy {
                pane,
                delta_px,
                viewport_height_px,
                content_height_px,
            } => {
                if let Some(tab) = self.pane_mut(pane).active_mut() {
                    let max_scroll = (content_height_px - viewport_height_px).max(0.0);
                    let next = (tab.scroll_offset_px + delta_px).clamp(0.0, max_scroll);
                    if (next - tab.scroll_offset_px).abs() > 0.1 {
                        tab.scroll_offset_px = next;
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }

            Action::ScrollTo {
                pane,
                offset_px,
                viewport_height_px,
                content_height_px,
            } => {
                if let Some(tab) = self.pane_mut(pane).active_mut() {
                    let max_scroll = (content_height_px - viewport_height_px).max(0.0);
                    let next = offset_px.clamp(0.0, max_scroll);
                    if (next - tab.scroll_offset_px).abs() > 0.1 {
                        tab.scroll_offset_px = next;
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }

            Action::EnsureFocusVisible {
                pane,
                viewport_height_px,
                row_height_px,
            } => {
                if let Some(tab) = self.pane_mut(pane).active_mut() {
                    if let Some(row) = tab.focus_row {
                        let row_top = row as f32 * row_height_px;
                        let row_bottom = row_top + row_height_px;
                        if row_top < tab.scroll_offset_px {
                            tab.scroll_offset_px = row_top;
                            effects.push(Effect::InvalidateUi);
                        } else if row_bottom > tab.scroll_offset_px + viewport_height_px {
                            tab.scroll_offset_px = (row_bottom - viewport_height_px).max(0.0);
                            effects.push(Effect::InvalidateUi);
                        }
                    }
                }
            }

            Action::PointerDown { pane, row, x, y } => {
                self.drag = DragState::Pending {
                    pane,
                    row,
                    start_x: x,
                    start_y: y,
                };
            }

            Action::PointerMove { x, y } => match &mut self.drag {
                DragState::Idle => {}
                DragState::Pending {
                    pane,
                    row,
                    start_x,
                    start_y,
                } => {
                    let dx = x - *start_x;
                    let dy = y - *start_y;
                    if (dx * dx + dy * dy).sqrt() >= DRAG_THRESHOLD_PX {
                        let source_pane = *pane;
                        let clicked_row = *row;
                        let (indices, paths) = self.collect_drag_items(source_pane, clicked_row);
                        if !paths.is_empty() {
                            self.drag = DragState::Active {
                                source_pane,
                                entry_indices: indices,
                                paths: paths.clone(),
                                current_x: x,
                                current_y: y,
                            };
                            effects.push(Effect::StartOleDrag { source_pane, paths });
                            effects.push(Effect::InvalidateUi);
                        }
                    }
                }
                DragState::Active {
                    current_x,
                    current_y,
                    ..
                } => {
                    *current_x = x;
                    *current_y = y;
                    effects.push(Effect::InvalidateUi);
                }
            },

            Action::DropOnPane(pane) => {
                if let DragState::Active {
                    source_pane, paths, ..
                } = std::mem::replace(&mut self.drag, DragState::Idle)
                {
                    if pane != source_pane {
                        if let Some(tab) = self.pane(pane).active() {
                            effects.extend(self.dispatch(Action::ImportFiles {
                                pane,
                                destination: tab.path.clone(),
                                paths,
                            }));
                        }
                    }
                    effects.push(Effect::InvalidateUi);
                }
            }
            Action::ImportFiles {
                pane,
                destination,
                paths,
            } => {
                if !paths.is_empty()
                    && !destination.is_virtual()
                    && !destination.is_archive()
                    && self
                        .pane(pane)
                        .active()
                        .is_some_and(|t| t.path == destination)
                    && paths
                        .iter()
                        .all(|p| !p.is_virtual() && p.parent().is_some())
                {
                    effects.push(Effect::CopyItems {
                        sources: paths,
                        dest_dir: destination,
                    });
                }
            }
            Action::PointerUp => {
                if !matches!(self.drag, DragState::Idle) {
                    self.drag = DragState::Idle;
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::StartInlineRename(pane) => {
                self.clear_transient_overlays();
                if self.begin_rename_on_focused(pane) {
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::EditRename(input) => {
                if let Some(r) = &self.inline_rename {
                    let mut chars: Vec<_> = r.text.chars().collect();
                    let mut start = r.selection_start.min(r.selection_end).min(chars.len());
                    let end = r.selection_start.max(r.selection_end).min(chars.len());
                    if input.is_none() && start == end {
                        start = start.saturating_sub(1)
                    }
                    chars.splice(start..end, input);
                    return self.dispatch(Action::UpdateRenameText {
                        text: chars.into_iter().collect(),
                        cursor_char: start + usize::from(input.is_some()),
                    });
                }
            }
            Action::UpdateRenameText { text, cursor_char } => {
                if let Some(rename) = &mut self.inline_rename {
                    rename.text = text;
                    rename.cursor_char = cursor_char;
                    rename.selection_start = cursor_char;
                    rename.selection_end = cursor_char;
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::SetImeComposition(comp) => {
                if let Some(rename) = &mut self.inline_rename {
                    rename.ime_composition = comp;
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::CommitInlineRename => {
                if let Some(rename) = self.inline_rename.take() {
                    self.emit_rename_effect(&rename, &mut effects);
                    self.focus = FocusTarget::FileList(rename.pane);
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::ChainInlineRename { forward } => {
                if let Some(rename) = self.inline_rename.take() {
                    let pane = rename.pane;
                    self.emit_rename_effect(&rename, &mut effects);
                    let delta = if forward { 1 } else { -1 };
                    let _ = self.dispatch(Action::MoveFocus {
                        pane,
                        delta,
                        extend_selection: false,
                    });
                    let _ = self.begin_rename_on_focused(pane);
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::CancelInlineRename => {
                if let Some(rename) = self.inline_rename.take() {
                    self.focus = FocusTarget::FileList(rename.pane);
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::BeginAddressEdit(pane) => {
                self.clear_transient_overlays();
                let current = self
                    .pane(pane)
                    .active()
                    .map(|t| t.path.to_platform_display(true))
                    .unwrap_or_default();
                let cursor_char = current.chars().count();
                self.active_pane = pane;
                self.address_edit = Some(AddressEditState {
                    pane,
                    text: current,
                    cursor_char,
                });
                self.focus = FocusTarget::AddressBar(pane);
                effects.push(Effect::InvalidateUi);
            }

            Action::UpdateAddressText { text, cursor_char } => {
                if let Some(edit) = &mut self.address_edit {
                    edit.text = text;
                    edit.cursor_char = cursor_char;
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::CommitAddressEdit => {
                if let Some(edit) = self.address_edit.take() {
                    let trimmed = edit.text.trim();
                    let cwd = self
                        .pane(edit.pane)
                        .active()
                        .map(|t| t.path.clone())
                        .unwrap_or_else(VfsPath::volumes_root);

                    // Muscle-Memory #1: `cmd` / `wt` / `pwsh` / `powershell` launches terminal in cwd.
                    if is_terminal_command(trimmed) {
                        self.focus = FocusTarget::FileList(edit.pane);
                        effects.push(Effect::LaunchTerminal {
                            shell: trimmed.to_ascii_lowercase(),
                            cwd,
                        });
                        effects.push(Effect::InvalidateUi);
                    } else if !trimmed.is_empty() {
                        let target = VfsPath::from_raw(trimmed);
                        return self.dispatch(Action::Navigate {
                            pane: edit.pane,
                            path: target,
                        });
                    } else {
                        self.focus = FocusTarget::FileList(edit.pane);
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }

            Action::CancelAddressEdit => {
                if let Some(edit) = self.address_edit.take() {
                    self.focus = FocusTarget::FileList(edit.pane);
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::FocusFilterInput(pane) => {
                self.clear_transient_overlays();
                self.active_pane = pane;
                self.focus = FocusTarget::FilterInput(pane);
                effects.push(Effect::InvalidateUi);
            }

            Action::ShellCommands { path, entries } => {
                if self.menu_path().as_ref() != Some(&path) || !self.shell_commands.is_empty() {
                    return effects;
                }
                if let Some(menu) = &mut self.context_menu {
                    for (verb, title) in entries
                        .into_iter()
                        .filter(|(v, t)| !v.is_empty() && !t.is_empty())
                        .take(4)
                    {
                        let i = self.shell_commands.len();
                        self.shell_commands.push((path.clone(), verb));
                        menu.items.push(ContextMenuItem {
                            command: ContextMenuCommand::Shell(i),
                            label: title,
                            shortcut: String::new(),
                            separator_before: i == 0,
                            enabled: true,
                        });
                    }
                    effects.push(Effect::InvalidateUi);
                }
            }
            Action::OpenContextMenu { x, y, pane, row } => {
                self.shell_commands.clear();
                self.clear_transient_overlays();
                self.active_pane = pane;
                if let Some(r) = row {
                    if let Some(tab) = self.pane_mut(pane).active_mut() {
                        if let Some(&idx) = tab.view_indices.get(r) {
                            if !tab.selected_entries.contains(&idx) {
                                tab.selected_entries.clear();
                                tab.selected_entries.insert(idx);
                                tab.focus_row = Some(r);
                                tab.anchor_row = Some(r);
                            }
                        }
                    }
                }
                let has_item = row.is_some();
                let is_dir = row
                    .and_then(|r| {
                        let tab = self.pane(pane).active()?;
                        let &idx = tab.view_indices.get(r)?;
                        Some(tab.snapshot.kind(idx).is_dir_like())
                    })
                    .unwrap_or(false);

                let has_clipboard = self.clipboard.is_some();
                let items = vec![
                    ContextMenuItem {
                        command: ContextMenuCommand::Open,
                        label: "Open".to_owned(),
                        shortcut: "Enter".to_owned(),
                        separator_before: false,
                        enabled: has_item,
                    },
                    ContextMenuItem {
                        command: ContextMenuCommand::OpenInNewTab,
                        label: "Open in New Tab".to_owned(),
                        shortcut: "Mid-Click".to_owned(),
                        separator_before: false,
                        enabled: is_dir,
                    },
                    ContextMenuItem {
                        command: ContextMenuCommand::OpenInTerminal,
                        label: "Open in Terminal".to_owned(),
                        shortcut: "wt".to_owned(),
                        separator_before: true,
                        enabled: true,
                    },
                    ContextMenuItem {
                        command: ContextMenuCommand::NewFolder,
                        label: "New Folder".to_owned(),
                        shortcut: "Ctrl+Shift+N".to_owned(),
                        separator_before: false,
                        enabled: true,
                    },
                    ContextMenuItem {
                        command: ContextMenuCommand::Cut,
                        label: "Cut".to_owned(),
                        shortcut: "Ctrl+X".to_owned(),
                        separator_before: true,
                        enabled: has_item,
                    },
                    ContextMenuItem {
                        command: ContextMenuCommand::Copy,
                        label: "Copy".to_owned(),
                        shortcut: "Ctrl+C".to_owned(),
                        separator_before: false,
                        enabled: has_item,
                    },
                    ContextMenuItem {
                        command: ContextMenuCommand::Paste,
                        label: "Paste".to_owned(),
                        shortcut: "Ctrl+V".to_owned(),
                        separator_before: false,
                        enabled: has_clipboard,
                    },
                    ContextMenuItem {
                        command: ContextMenuCommand::Rename,
                        label: "Rename".to_owned(),
                        shortcut: "F2".to_owned(),
                        separator_before: false,
                        enabled: has_item,
                    },
                    ContextMenuItem {
                        command: ContextMenuCommand::Trash,
                        label: "Move to Recycle Bin".to_owned(),
                        shortcut: "Del".to_owned(),
                        separator_before: false,
                        enabled: has_item,
                    },
                    ContextMenuItem {
                        command: ContextMenuCommand::CopyPath,
                        label: "Copy Path".to_owned(),
                        shortcut: "Ctrl+Shift+C".to_owned(),
                        separator_before: false,
                        enabled: has_item,
                    },
                    ContextMenuItem {
                        command: ContextMenuCommand::TogglePreview,
                        label: "Toggle Preview Pane".to_owned(),
                        shortcut: "Alt+P".to_owned(),
                        separator_before: true,
                        enabled: true,
                    },
                    ContextMenuItem {
                        command: ContextMenuCommand::Properties,
                        label: "Properties".to_owned(),
                        shortcut: "Alt+Enter".to_owned(),
                        separator_before: false,
                        enabled: has_item,
                    },
                ];

                self.context_menu = Some(ContextMenuState {
                    x,
                    y,
                    pane,
                    row,
                    items,
                });
                self.focus = FocusTarget::ContextMenu;
                effects.push(Effect::InvalidateUi);
            }

            Action::InvokeContextMenuCommand(cmd) => {
                let Some(menu) = self.context_menu.take() else {
                    return effects;
                };
                self.focus = FocusTarget::FileList(menu.pane);
                match cmd {
                    ContextMenuCommand::Shell(i) => {
                        if let Some((path, verb)) = self.shell_commands.get(i) {
                            effects.push(Effect::RunShellVerb {
                                path: path.clone(),
                                verb: verb.clone(),
                            });
                        }
                    }
                    ContextMenuCommand::Open => {
                        if let Some(r) = menu.row {
                            return self.activate_row(menu.pane, r);
                        }
                    }
                    ContextMenuCommand::OpenInNewTab => {
                        if let Some(r) = menu.row {
                            return self.dispatch(Action::MiddleClickRow {
                                pane: menu.pane,
                                row: r,
                            });
                        }
                    }
                    ContextMenuCommand::OpenInTerminal => {
                        if let Some(tab) = self.pane(menu.pane).active() {
                            effects.push(Effect::LaunchTerminal {
                                shell: "wt".to_owned(),
                                cwd: tab.path.clone(),
                            });
                        }
                    }
                    ContextMenuCommand::NewFolder => {
                        return self.dispatch(Action::CreateNewFolder(menu.pane));
                    }
                    ContextMenuCommand::Cut => {
                        return self.dispatch(Action::CutSelection(menu.pane));
                    }
                    ContextMenuCommand::Copy => {
                        return self.dispatch(Action::CopySelection(menu.pane));
                    }
                    ContextMenuCommand::Paste => {
                        return self.dispatch(Action::PasteIntoPane(menu.pane));
                    }
                    ContextMenuCommand::Rename => {
                        return self.dispatch(Action::StartInlineRename(menu.pane));
                    }
                    ContextMenuCommand::Trash => {
                        return self.dispatch(Action::TrashSelection(menu.pane));
                    }
                    ContextMenuCommand::Properties => {
                        return self.dispatch(Action::OpenProperties(menu.pane));
                    }
                    ContextMenuCommand::CopyPath => {
                        if let Some(r) = menu.row {
                            if let Some(tab) = self.pane(menu.pane).active() {
                                if let Some(&idx) = tab.view_indices.get(r) {
                                    let path = tab.path.join(tab.snapshot.name(idx));
                                    effects.push(Effect::CopyPathToClipboard { path });
                                }
                            }
                        }
                    }
                    ContextMenuCommand::TogglePreview => {
                        return self.dispatch(Action::TogglePreviewPane);
                    }
                }
                effects.push(Effect::InvalidateUi);
            }

            Action::DismissContextMenu => {
                if let Some(menu) = self.context_menu.take() {
                    self.focus = FocusTarget::FileList(menu.pane);
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::SetTransferJobs(jobs) => {
                self.transfer_jobs = jobs;
                effects.push(Effect::InvalidateUi);
            }

            Action::ToggleTransferDrawer => {
                self.transfer_drawer_open = !self.transfer_drawer_open;
                effects.push(Effect::InvalidateUi);
            }

            Action::OpenCommandPalette { backend_label } => {
                self.clear_transient_overlays();
                let token = self.next_search_token;
                self.next_search_token = self.next_search_token.saturating_add(1);
                self.command_palette = Some(CommandPaletteState {
                    token,
                    query: String::new(),
                    backend_label,
                    results: Vec::new(),
                    selected: 0,
                    loading: false,
                });
                self.focus = FocusTarget::CommandPalette;
                effects.push(Effect::InvalidateUi);
            }

            Action::UpdatePaletteQuery(query) => {
                let root = self
                    .pane(self.active_pane)
                    .active()
                    .filter(|t| !t.path.is_virtual())
                    .map(|t| t.path.clone());
                let token = self.next_search_token;
                self.next_search_token = self.next_search_token.saturating_add(1);
                if let Some(pal) = &mut self.command_palette {
                    pal.token = token;
                    pal.query = query.clone();
                    pal.selected = 0;
                    if query.trim().is_empty() {
                        pal.results.clear();
                        pal.loading = false;
                    } else {
                        pal.loading = true;
                        effects.push(Effect::RunGlobalSearch { token, root, query });
                    }
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::SetPaletteResults {
                token,
                backend_label,
                results,
            } => {
                if let Some(pal) = &mut self.command_palette {
                    if pal.token != token {
                        return effects;
                    }
                    pal.backend_label = backend_label;
                    pal.results = results;
                    pal.selected = 0;
                    pal.loading = false;
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::MovePaletteSelection(delta) => {
                if let Some(pal) = &mut self.command_palette {
                    if !pal.results.is_empty() {
                        let next = (pal.selected as isize + delta)
                            .clamp(0, (pal.results.len() - 1) as isize)
                            as usize;
                        pal.selected = next;
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }

            Action::CommitPaletteSelection => {
                if let Some(pal) = self.command_palette.take() {
                    self.focus = FocusTarget::FileList(self.active_pane);
                    if let Some(hit) = pal.results.get(pal.selected) {
                        let dest = if hit.is_dir {
                            hit.path.clone()
                        } else {
                            hit.path.parent().unwrap_or_else(|| hit.path.clone())
                        };
                        return self.dispatch(Action::Navigate {
                            pane: self.active_pane,
                            path: dest,
                        });
                    }
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::DismissCommandPalette => {
                if self.command_palette.take().is_some() {
                    self.focus = FocusTarget::FileList(self.active_pane);
                    effects.push(Effect::InvalidateUi);
                }
            }

            Action::FolderSizeComputed {
                pane,
                tab_id,
                dir_path,
                folder_name,
                size_bytes,
            } => {
                if let Some(tab) = self.pane_mut(pane).tabs.iter_mut().find(|t| t.id == tab_id) {
                    if tab.path == dir_path {
                        tab.folder_sizes.insert(folder_name, size_bytes);
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }

            Action::OpenModal => {
                self.clear_transient_overlays();
                self.focus = FocusTarget::ModalDialog;
                effects.push(Effect::InvalidateUi);
            }

            Action::DismissModal => {
                self.focus = FocusTarget::FileList(self.active_pane);
                effects.push(Effect::InvalidateUi);
            }

            // Every history-screen action was already routed to `dispatch_history_action`
            // before this match; these empty arms keep the main reducer exhaustive.
            Action::OpenHistory
            | Action::CloseHistory
            | Action::HistoryOverviewLoaded(_)
            | Action::HistoryGitProbeFinished { .. }
            | Action::HistoryOpenGitActions
            | Action::HistoryGitStageAll
            | Action::HistoryGitUnstageAll
            | Action::HistoryGraphZoom { .. }
            | Action::HistoryGraphPan { .. }
            | Action::HistoryGraphFit
            | Action::HistoryGraphToggleFold
            | Action::HistoryGraphLocateCurrent
            | Action::HistoryGraphSelectNeighbor { .. }
            | Action::HistoryTutorialStart
            | Action::HistoryTutorialAdvance
            | Action::HistoryTutorialBack
            | Action::HistoryTutorialReset
            | Action::HistoryTutorialExit
            | Action::HistoryLoadFailed(_)
            | Action::SetHistoryMode(_)
            | Action::HistorySelectNote(_)
            | Action::HistoryPreviewLoaded { .. }
            | Action::HistoryPreviewFailed { .. }
            | Action::HistoryOpenFolder(_)
            | Action::HistoryPreviewParent
            | Action::HistoryCompareWithCurrent
            | Action::HistoryCompareStep { .. }
            | Action::HistoryCompareSwap
            | Action::HistoryCompareLoaded { .. }
            | Action::HistoryCompareFailed { .. }
            | Action::HistoryRequestRestore { .. }
            | Action::HistoryRequestRestorePath { .. }
            | Action::HistoryTogglePin { .. }
            | Action::HistoryReturnToNow
            | Action::HistoryPinStateUpdated { .. }
            | Action::HistoryRestorePlanReady(_)
            | Action::HistoryConfirmRestore
            | Action::HistorySaveAs
            | Action::HistoryRequestUndo { .. }
            | Action::HistoryRequestCreatePoint
            | Action::HistoryRequestMerge { .. }
            | Action::HistoryMergePlanReady(_)
            | Action::HistoryConfirmMerge { .. }
            | Action::HistoryRequestGc
            | Action::HistoryToggleGcForgetLinks
            | Action::HistoryGcPlanReady(_)
            | Action::HistoryConfirmGc
            | Action::HistoryCancelDialog
            | Action::HistoryPreviewFolderTyped(_)
            | Action::HistoryOperationFinished { .. }
            | Action::HistoryStalePreview(_)
            | Action::HistoryRecoveryViewLoaded(_)
            | Action::HistoryRecoveryRetry
            | Action::HistoryRecoveryAccept
            | Action::HistoryRecoveryExport
            | Action::HistoryScrollBy { .. }
            | Action::Compare(_)
            | Action::Assistant(_) => {}
        }

        effects
    }

    /// Builds an immutable `ViewModel` snapshot for the renderer (`app-win` & `ui-gallery`).
    pub fn view_model(&self) -> ViewModel {
        let cut = self
            .clipboard
            .as_ref()
            .filter(|c| c.mode == ClipboardMode::Cut);
        ViewModel {
            left: build_pane_vm(&self.left, self.active_pane == PaneId::Left, cut),
            right: if self.dual_pane {
                Some(build_pane_vm(
                    &self.right,
                    self.active_pane == PaneId::Right,
                    cut,
                ))
            } else {
                None
            },
            active_pane: self.active_pane,
            theme: self.theme,
            density: self.density,
            view_mode: self.view_mode,
            sidebar_visible: self.sidebar_visible,
            sidebar_width: self.sidebar_width,
            sidebar_entries: self.sidebar_entries.clone(),
            preview_pane_open: self.preview_pane_open,
            preview_snippet: self.preview_snippet.clone(),
            toast: self.toast.clone(),
            focus: self.focus,
            inline_rename: self.inline_rename.clone(),
            address_edit: self.address_edit.clone(),
            context_menu: self.context_menu.clone(),
            command_palette: self.command_palette.clone(),
            transfer_jobs: self.transfer_jobs.clone(),
            transfer_drawer_open: self.transfer_drawer_open,
            history: self.history.clone(),
            compare: self.compare.clone(),
            dialog_assistant: self.dialog_assistant.clone(),
            is_dragging: matches!(self.drag, DragState::Active { .. }),
        }
    }

    fn build_clipboard(&self, pane: PaneId, mode: ClipboardMode) -> Option<FileClipboard> {
        let tab = self.pane(pane).active()?;
        if tab.selected_entries.is_empty() || tab.path.is_virtual() {
            return None;
        }
        let mut paths = Vec::with_capacity(tab.selected_entries.len());
        let mut entry_names = BTreeSet::new();
        for &idx in &tab.selected_entries {
            let name = tab.snapshot.name(idx);
            paths.push(tab.path.join(name));
            entry_names.insert(name.to_owned());
        }
        Some(FileClipboard {
            mode,
            source_dir: tab.path.clone(),
            paths,
            entry_names,
        })
    }

    pub fn selected_paths(&self, pane: PaneId) -> Vec<VfsPath> {
        let Some(tab) = self.pane(pane).active() else {
            return Vec::new();
        };
        if tab.path.is_virtual() || tab.path.is_archive() {
            return Vec::new();
        }
        tab.selected_entries
            .iter()
            .map(|&idx| tab.path.join(tab.snapshot.name(idx)))
            .collect()
    }

    /// Returns the currently focused file/folder path in `pane` (if non-virtual).
    pub fn focused_path(&self, pane: PaneId) -> Option<VfsPath> {
        let tab = self.pane(pane).active()?;
        if tab.path.is_virtual() {
            return None;
        }
        let row = tab.focus_row?;
        let &idx = tab.view_indices.get(row)?;
        Some(tab.path.join(tab.snapshot.name(idx)))
    }

    /// Returns the focused file path only when it is a regular file (for MotW-safe preview).
    pub fn focused_regular_file(&self, pane: PaneId) -> Option<VfsPath> {
        let tab = self.pane(pane).active()?;
        if tab.path.is_virtual() {
            return None;
        }
        let row = tab.focus_row?;
        let &idx = tab.view_indices.get(row)?;
        if tab.snapshot.kind(idx) != EntryKind::File {
            return None;
        }
        Some(tab.path.join(tab.snapshot.name(idx)))
    }

    fn begin_rename_on_focused(&mut self, pane: PaneId) -> bool {
        let Some(tab) = self.pane(pane).active() else {
            return false;
        };
        let Some(row) = tab.focus_row else {
            return false;
        };
        let Some(&entry_idx) = tab.view_indices.get(row) else {
            return false;
        };
        let name = tab.snapshot.name(entry_idx).to_owned();
        let is_dir = tab.snapshot.kind(entry_idx).is_dir_like();
        let stem_chars = compute_stem_char_len(&name, is_dir);
        self.inline_rename = Some(InlineRenameState {
            pane,
            entry_idx,
            original_name: name.clone(),
            text: name,
            selection_start: 0,
            selection_end: stem_chars,
            cursor_char: stem_chars,
            ime_composition: String::new(),
        });
        self.active_pane = pane;
        self.focus = FocusTarget::InlineRename(pane);
        true
    }

    fn emit_rename_effect(&self, rename: &InlineRenameState, effects: &mut Vec<Effect>) {
        let trimmed = rename.text.trim();
        if !trimmed.is_empty() && trimmed != rename.original_name {
            if let Some(tab) = self.pane(rename.pane).active() {
                let from = tab.path.join(&rename.original_name);
                effects.push(Effect::RequestRename {
                    pane: rename.pane,
                    from,
                    new_name: trimmed.to_owned(),
                });
            }
        }
    }

    fn navigate_history(&mut self, pane: PaneId, back: bool, effects: &mut Vec<Effect>) {
        self.clear_transient_overlays();
        let token = self.alloc_load_token();
        if let Some(tab) = self.pane_mut(pane).active_mut() {
            let next_path = if back {
                tab.back_stack.pop()
            } else {
                tab.forward_stack.pop()
            };
            if let Some(dest) = next_path {
                if back {
                    tab.forward_stack.push(tab.path.clone());
                } else {
                    tab.back_stack.push(tab.path.clone());
                }
                let tab_id = tab.id;
                begin_tab_load(tab, dest.clone(), token);
                self.active_pane = pane;
                self.focus = FocusTarget::FileList(pane);
                effects.push(Effect::CancelLoad { pane, tab_id });
                effects.push(Effect::LoadDirectory {
                    pane,
                    tab_id,
                    token,
                    path: dest,
                });
                effects.push(Effect::InvalidateUi);
            }
        }
    }

    fn activate_row(&mut self, pane: PaneId, row: usize) -> Vec<Effect> {
        let maybe_target = self.pane(pane).active().and_then(|tab| {
            let &entry_idx = tab.view_indices.get(row)?;
            let name = tab.snapshot.name(entry_idx);
            let kind = tab.snapshot.kind(entry_idx);
            let target = if kind == EntryKind::Volume {
                VfsPath::from_raw(name)
            } else {
                tab.path.join(name)
            };
            let enter_archive = !tab.path.is_archive()
                && !tab.path.is_virtual()
                && kind == EntryKind::File
                && VfsPath::is_supported_archive_name(name);
            Some((kind, target, enter_archive))
        });

        match maybe_target {
            Some((kind, target, _)) if kind.is_dir_like() => {
                self.dispatch(Action::Navigate { pane, path: target })
            }
            Some((_, target, true)) => self.dispatch(Action::Navigate {
                pane,
                path: VfsPath::archive_root(&target),
            }),
            Some((_, target, false)) => vec![Effect::OpenFile { path: target }],
            None => Vec::new(),
        }
    }

    fn collect_drag_items(&self, pane: PaneId, clicked_row: usize) -> (Vec<u32>, Vec<VfsPath>) {
        let Some(tab) = self.pane(pane).active() else {
            return (Vec::new(), Vec::new());
        };
        let Some(&clicked_idx) = tab.view_indices.get(clicked_row) else {
            return (Vec::new(), Vec::new());
        };
        let indices: Vec<u32> = if tab.selected_entries.contains(&clicked_idx) {
            tab.selected_entries.iter().copied().collect()
        } else {
            vec![clicked_idx]
        };
        let paths = indices
            .iter()
            .map(|&idx| tab.path.join(tab.snapshot.name(idx)))
            .collect();
        (indices, paths)
    }

    fn clear_transient_overlays(&mut self) {
        self.inline_rename = None;
        self.address_edit = None;
        self.context_menu = None;
        self.command_palette = None;
    }
}

fn compute_stem_char_len(name: &str, is_dir: bool) -> usize {
    if is_dir {
        return name.chars().count();
    }
    if let Some(dot_byte) = name.rfind('.') {
        if dot_byte > 0 {
            return name[..dot_byte].chars().count();
        }
    }
    name.chars().count()
}

fn is_terminal_command(input: &str) -> bool {
    matches!(
        input.to_ascii_lowercase().as_str(),
        "cmd" | "cmd.exe" | "wt" | "wt.exe" | "pwsh" | "pwsh.exe" | "powershell"
    )
}

fn begin_tab_load(tab: &mut TabState, path: VfsPath, token: LoadToken) {
    tab.title = tab_title_for(&path);
    tab.path = path;
    tab.loading = true;
    tab.load_token = token;
    tab.error = None;
}

fn tab_title_for(path: &VfsPath) -> String {
    if path.is_virtual() {
        "This PC".to_owned()
    } else {
        path.file_name().to_owned()
    }
}

/// Immutable UI projection rendered by `app-win` and `ui-gallery`.
#[derive(Debug, Clone)]
pub struct ViewModel {
    pub left: PaneViewModel,
    pub right: Option<PaneViewModel>,
    pub active_pane: PaneId,
    pub theme: ThemeMode,
    pub density: RowDensity,
    pub view_mode: ViewMode,
    pub sidebar_visible: bool,
    pub sidebar_width: f32,
    pub sidebar_entries: Vec<SidebarEntry>,
    pub preview_pane_open: bool,
    pub preview_snippet: Option<PreviewSnippet>,
    pub toast: Option<ToastMessage>,
    pub focus: FocusTarget,
    pub inline_rename: Option<InlineRenameState>,
    pub address_edit: Option<AddressEditState>,
    pub context_menu: Option<ContextMenuState>,
    pub command_palette: Option<CommandPaletteState>,
    pub transfer_jobs: Vec<TransferJobSummary>,
    pub transfer_drawer_open: bool,
    pub history: Option<HistoryUiState>,
    pub compare: Option<CompareUiState>,
    pub dialog_assistant: DialogAssistantUiState,
    pub is_dragging: bool,
}

impl ViewModel {
    pub fn active_pane_vm(&self) -> &PaneViewModel {
        match self.active_pane {
            PaneId::Left => &self.left,
            PaneId::Right => self.right.as_ref().unwrap_or(&self.left),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TabChipViewModel {
    pub id: TabId,
    pub title: String,
    pub active: bool,
    pub loading: bool,
}

#[derive(Debug, Clone)]
pub struct PaneViewModel {
    pub id: PaneId,
    pub active: bool,
    pub tabs: Vec<TabChipViewModel>,
    pub path: VfsPath,
    pub breadcrumbs: Vec<(String, VfsPath)>,
    pub snapshot: Arc<DirectorySnapshot>,
    pub view_indices: Vec<u32>,
    pub sort: SortSpec,
    pub filter_query: String,
    pub show_hidden: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub focus_row: Option<usize>,
    pub selected_entries: BTreeSet<u32>,
    pub cut_entry_names: BTreeSet<String>,
    pub scroll_offset_px: f32,
    pub total_items: usize,
    pub visible_items: usize,
    pub selected_count: usize,
    pub selected_bytes: u64,
    pub volume_free_bytes: Option<u64>,
    pub volume_total_bytes: Option<u64>,
    pub folder_sizes: HashMap<String, u64>,
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

/// Borrowed row info helper for rendering a visible viewport row in O(1).
#[derive(Debug, Clone, Copy)]
pub struct VisibleRow<'a> {
    pub row_index: usize,
    pub entry_index: u32,
    pub name: &'a str,
    pub extension: &'a str,
    pub kind: EntryKind,
    pub size: u64,
    pub computed_folder_size: Option<u64>,
    pub modified_ns: i64,
    pub flags: EntryFlags,
    pub cloud_status: CloudStatus,
    pub selected: bool,
    pub focused: bool,
    pub is_cut: bool,
}

impl PaneViewModel {
    pub fn visible_row(&self, row_index: usize) -> Option<VisibleRow<'_>> {
        let &entry_index = self.view_indices.get(row_index)?;
        let entry = self.snapshot.entry(entry_index)?;
        let computed_folder_size = if entry.kind.is_dir_like() {
            self.folder_sizes.get(entry.name).copied()
        } else {
            None
        };
        Some(VisibleRow {
            row_index,
            entry_index,
            name: entry.name,
            extension: entry.extension,
            kind: entry.kind,
            size: entry.size,
            computed_folder_size,
            modified_ns: entry.modified_ns,
            flags: entry.flags,
            cloud_status: entry.cloud_status,
            selected: self.selected_entries.contains(&entry_index),
            focused: self.focus_row == Some(row_index),
            is_cut: self.cut_entry_names.contains(entry.name),
        })
    }

    pub fn focused_visible_row(&self) -> Option<VisibleRow<'_>> {
        self.focus_row.and_then(|r| self.visible_row(r))
    }
}

fn build_pane_vm(pane: &PaneState, active: bool, cut: Option<&FileClipboard>) -> PaneViewModel {
    let tabs = pane
        .tabs
        .iter()
        .enumerate()
        .map(|(idx, t)| TabChipViewModel {
            id: t.id,
            title: t.title.clone(),
            active: idx == pane.active_tab,
            loading: t.loading,
        })
        .collect();

    if let Some(tab) = pane.active() {
        let cut_entry_names = cut
            .filter(|c| c.source_dir == tab.path)
            .map(|c| c.entry_names.clone())
            .unwrap_or_default();
        let selected_bytes: u64 = tab
            .selected_entries
            .iter()
            .filter(|&&idx| !tab.snapshot.kind(idx).is_dir_like())
            .map(|&idx| tab.snapshot.size(idx))
            .sum();

        PaneViewModel {
            id: pane.id,
            active,
            tabs,
            path: tab.path.clone(),
            breadcrumbs: tab.path.breadcrumbs(),
            snapshot: Arc::clone(&tab.snapshot),
            view_indices: tab.view_indices.clone(),
            sort: tab.sort,
            filter_query: tab.filter.query.clone(),
            show_hidden: tab.filter.show_hidden,
            loading: tab.loading,
            error: tab.error.clone(),
            focus_row: tab.focus_row,
            selected_entries: tab.selected_entries.clone(),
            cut_entry_names,
            scroll_offset_px: tab.scroll_offset_px,
            total_items: tab.snapshot.len(),
            visible_items: tab.view_indices.len(),
            selected_count: tab.selected_entries.len(),
            selected_bytes,
            volume_free_bytes: tab.volume_free_bytes,
            volume_total_bytes: tab.volume_total_bytes,
            folder_sizes: tab.folder_sizes.clone(),
            can_go_back: !tab.back_stack.is_empty(),
            can_go_forward: !tab.forward_stack.is_empty(),
        }
    } else {
        let empty = Arc::new(DirectorySnapshot::empty(VfsPath::volumes_root()));
        PaneViewModel {
            id: pane.id,
            active,
            tabs,
            path: VfsPath::volumes_root(),
            breadcrumbs: Vec::new(),
            snapshot: empty,
            view_indices: Vec::new(),
            sort: SortSpec::default(),
            filter_query: String::new(),
            show_hidden: false,
            loading: false,
            error: None,
            focus_row: None,
            selected_entries: BTreeSet::new(),
            cut_entry_names: BTreeSet::new(),
            scroll_offset_px: 0.0,
            total_items: 0,
            visible_items: 0,
            selected_count: 0,
            selected_bytes: 0,
            volume_free_bytes: None,
            volume_total_bytes: None,
            folder_sizes: HashMap::new(),
            can_go_back: false,
            can_go_forward: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_model::{DirectorySnapshotBuilder, FileId, SnapshotEntryInput};

    #[test]
    fn permanent_delete_request_never_immediately_mutates() {
        let p = VfsPath::from_raw("C:/Work");
        let (mut state, _) = AppState::new(p.clone(), p, None);
        let pane = PaneId::Left;
        state.dispatch(Action::SnapshotLoaded {
            pane,
            tab_id: TabId(1),
            token: LoadToken(1),
            snapshot: sample_snapshot("C:/Work"),
            volume_free_bytes: None,
            volume_total_bytes: None,
        });
        state.dispatch(Action::SelectAll(pane));
        assert_eq!(state.selected_paths(pane).len(), 4);
        let effects = state.dispatch(Action::PermanentDeleteSelection(pane));
        assert!(!effects
            .iter()
            .any(|e| matches!(e, Effect::PermanentDeleteItems { .. })));
        state.dispatch(Action::DismissToast);
        assert!(state
            .dispatch(Action::ConfirmPermanentDelete(pane))
            .is_empty());
        state.dispatch(Action::PermanentDeleteSelection(pane));
        let confirmed = state.dispatch(Action::ConfirmPermanentDelete(pane));
        assert!(confirmed
            .iter()
            .any(|e| matches!(e,Effect::PermanentDeleteItems{paths,..} if paths.len()==4)));
        assert!(state
            .dispatch(Action::ConfirmPermanentDelete(pane))
            .is_empty());
    }

    fn sample_snapshot(path: &str) -> Arc<DirectorySnapshot> {
        let mut b = DirectorySnapshotBuilder::with_capacity(VfsPath::from_raw(path), 4);
        for (i, (name, kind, size)) in [
            ("Docs", EntryKind::Directory, 0),
            ("alpha2.txt", EntryKind::File, 200),
            ("alpha10.txt", EntryKind::File, 100),
            ("beta.rs", EntryKind::File, 500),
        ]
        .into_iter()
        .enumerate()
        {
            b.push(SnapshotEntryInput {
                name,
                file_id: FileId::new(1, (i + 1) as u128),
                kind,
                size,
                modified_ns: (i as i64 + 1) * 1_000_000_000,
                created_ns: 1_000_000_000,
                flags: EntryFlags::empty(),
                cloud_status: CloudStatus::Local,
            });
        }
        Arc::new(b.build())
    }

    #[test]
    fn pane_a_stalled_load_never_blocks_pane_b_navigation_and_selection() {
        let (mut state, init_effects) = AppState::new(
            VfsPath::from_raw("//slow-nas/share"),
            VfsPath::from_raw("C:/Work"),
            None,
        );
        assert_eq!(init_effects.len(), 4);

        let _ = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Right,
            tab_id: TabId(2),
            token: LoadToken(2),
            snapshot: sample_snapshot("C:/Work"),
            volume_free_bytes: Some(100_000),
            volume_total_bytes: Some(500_000),
        });

        let vm = state.view_model();
        assert!(vm.left.loading);
        assert!(vm
            .right
            .as_ref()
            .is_some_and(|r| !r.loading && r.visible_items == 4));

        // Clicking RefreshOrStop while Left pane is stalled cancels load cleanly (`NAV-01`).
        let stop_eff = state.dispatch(Action::RefreshOrStop(PaneId::Left));
        assert!(stop_eff.iter().any(|e| matches!(
            e,
            Effect::CancelLoad {
                pane: PaneId::Left,
                ..
            }
        )));
        assert!(!state.view_model().left.loading);
    }

    #[test]
    fn snapshot_failed_clears_previous_directory_rows_and_surfaces_error() {
        let dir_a = VfsPath::from_raw("/Users/dev/work");
        let trash = VfsPath::from_raw("/Users/dev/.Trash");
        let (mut state, _) = AppState::new(dir_a.clone(), dir_a.clone(), None);
        let tab_id = state.left.tabs[0].id;
        let tok1 = state.left.tabs[0].load_token;

        let mut b = DirectorySnapshotBuilder::with_capacity(dir_a, 2);
        b.push(SnapshotEntryInput {
            name: "alpha.txt",
            file_id: FileId::new(1, 1),
            kind: EntryKind::File,
            size: 42,
            modified_ns: 0,
            created_ns: 0,
            flags: EntryFlags::empty(),
            cloud_status: CloudStatus::Local,
        });
        let _ = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Left,
            tab_id,
            token: tok1,
            snapshot: Arc::new(b.build()),
            volume_free_bytes: None,
            volume_total_bytes: None,
        });
        assert_eq!(state.view_model().left.visible_items, 1);

        let _ = state.dispatch(Action::Navigate {
            pane: PaneId::Left,
            path: trash,
        });
        let tok2 = state.left.tabs[0].load_token;
        let _ = state.dispatch(Action::SnapshotFailed {
            pane: PaneId::Left,
            tab_id,
            token: tok2,
            error: "Operation not permitted".to_owned(),
        });

        let vm = state.view_model();
        assert_eq!(vm.left.visible_items, 0);
        assert_eq!(vm.left.selected_count, 0);
        assert_eq!(vm.left.error.as_deref(), Some("Operation not permitted"));
    }

    #[test]
    fn stale_snapshot_token_is_discarded() {
        let (mut state, _) =
            AppState::new(VfsPath::from_raw("C:/A"), VfsPath::from_raw("C:/B"), None);
        let _ = state.dispatch(Action::Navigate {
            pane: PaneId::Left,
            path: VfsPath::from_raw("C:/A/sub"),
        });
        let eff = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Left,
            tab_id: TabId(1),
            token: LoadToken(1),
            snapshot: sample_snapshot("C:/A"),
            volume_free_bytes: None,
            volume_total_bytes: None,
        });
        assert!(eff.is_empty());
        assert!(state.view_model().left.loading);
    }

    #[test]
    fn drag_threshold_and_pointer_lifecycle_are_deterministic() {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("C:/Work"),
            VfsPath::from_raw("D:/Backup"),
            None,
        );
        let _ = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Left,
            tab_id: TabId(1),
            token: LoadToken(1),
            snapshot: sample_snapshot("C:/Work"),
            volume_free_bytes: None,
            volume_total_bytes: None,
        });

        let _ = state.dispatch(Action::PointerDown {
            pane: PaneId::Left,
            row: 1,
            x: 100.0,
            y: 100.0,
        });
        assert!(state
            .dispatch(Action::PointerMove { x: 102.0, y: 102.0 })
            .is_empty());
        assert!(!state.view_model().is_dragging);

        let eff_drag = state.dispatch(Action::PointerMove { x: 112.0, y: 100.0 });
        assert!(state.view_model().is_dragging);
        assert!(eff_drag
            .iter()
            .any(|e| matches!(e, Effect::StartOleDrag { .. })));

        let drop = state.dispatch(Action::DropOnPane(PaneId::Right));
        assert!(drop
            .iter()
            .any(|e| matches!(e,Effect::CopyItems{sources,..} if !sources.is_empty())));
        assert!(state.dispatch(Action::DropOnPane(PaneId::Right)).is_empty());
        assert!(!state.view_model().is_dragging);
    }

    #[test]
    fn f2_selects_stem_only_and_tab_chains_rename_and_restores_focus() {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("C:/Work"),
            VfsPath::from_raw("D:/Backup"),
            None,
        );
        let _ = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Left,
            tab_id: TabId(1),
            token: LoadToken(1),
            snapshot: sample_snapshot("C:/Work"),
            volume_free_bytes: None,
            volume_total_bytes: None,
        });
        let _ = state.dispatch(Action::ClickRow {
            pane: PaneId::Left,
            row: 1, // "alpha2.txt"
            ctrl: false,
            shift: false,
        });

        let _ = state.dispatch(Action::StartInlineRename(PaneId::Left));
        assert_eq!(state.focus, FocusTarget::InlineRename(PaneId::Left));
        // "alpha2" has 6 chars (excludes ".txt").
        assert!(state
            .inline_rename
            .as_ref()
            .is_some_and(|r| r.selection_start == 0 && r.selection_end == 6));

        let _ = state.dispatch(Action::EditRename(Some('新')));
        let _ = state.dispatch(Action::EditRename(Some('名')));
        let _ = state.dispatch(Action::EditRename(None));
        assert!(state
            .inline_rename
            .as_ref()
            .is_some_and(|r| r.text == "新.txt" && r.cursor_char == 1));
        // Tab chains rename to row 2 ("alpha10.txt").
        let _ = state.dispatch(Action::ChainInlineRename { forward: true });
        assert!(state
            .inline_rename
            .as_ref()
            .is_some_and(|r| r.original_name == "alpha10.txt" && r.selection_end == 7));

        let _ = state.dispatch(Action::CancelInlineRename);
        assert!(state.inline_rename.is_none());
        assert_eq!(state.focus, FocusTarget::FileList(PaneId::Left));
    }

    #[test]
    fn address_bar_launches_terminal_and_reopen_closed_tab_works() {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("C:/Work"),
            VfsPath::from_raw("D:/Backup"),
            None,
        );
        let _ = state.dispatch(Action::BeginAddressEdit(PaneId::Left));
        let _ = state.dispatch(Action::UpdateAddressText {
            text: "wt".to_owned(),
            cursor_char: 2,
        });
        let eff = state.dispatch(Action::CommitAddressEdit);
        assert!(eff.iter().any(|e| matches!(
            e,
            Effect::LaunchTerminal { shell, cwd } if shell == "wt" && cwd == &VfsPath::from_raw("C:/Work")
        )));
        assert_eq!(state.focus, FocusTarget::FileList(PaneId::Left));

        // New tab -> Close tab -> ReopenClosedTab (`Ctrl+Shift+T`).
        let _ = state.dispatch(Action::NewTab {
            pane: PaneId::Left,
            path: VfsPath::from_raw("C:/Temp"),
        });
        let tab_id = state.left.active().map(|t| t.id);
        assert!(tab_id.is_some());
        if let Some(id) = tab_id {
            let _ = state.dispatch(Action::CloseTab {
                pane: PaneId::Left,
                tab_id: id,
            });
        }
        assert_eq!(state.left.tabs.len(), 1);
        let _ = state.dispatch(Action::ReopenClosedTab);
        assert_eq!(state.left.tabs.len(), 2);
        assert_eq!(state.view_model().left.path, VfsPath::from_raw("C:/Temp"));
    }

    #[test]
    fn cut_dims_items_and_escape_restores_and_context_menu_restores_focus() {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("C:/Work"),
            VfsPath::from_raw("D:/Backup"),
            None,
        );
        let _ = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Left,
            tab_id: TabId(1),
            token: LoadToken(1),
            snapshot: sample_snapshot("C:/Work"),
            volume_free_bytes: None,
            volume_total_bytes: None,
        });
        let _ = state.dispatch(Action::ClickRow {
            pane: PaneId::Left,
            row: 3, // "beta.rs" (500 bytes)
            ctrl: false,
            shift: false,
        });
        let _ = state.dispatch(Action::CutSelection(PaneId::Left));
        let vm = state.view_model();
        assert_eq!(vm.left.selected_bytes, 500);
        assert!(vm.left.visible_row(3).is_some_and(|r| r.is_cut));

        let _ = state.dispatch(Action::ClearCutClipboard);
        assert!(state
            .view_model()
            .left
            .visible_row(3)
            .is_some_and(|r| !r.is_cut));

        let _ = state.dispatch(Action::OpenContextMenu {
            x: 200.0,
            y: 200.0,
            pane: PaneId::Left,
            row: Some(3),
        });
        assert_eq!(state.focus, FocusTarget::ContextMenu);
        let _ = state.dispatch(Action::DismissContextMenu);
        assert_eq!(state.focus, FocusTarget::FileList(PaneId::Left));
    }

    #[test]
    fn mouse_side_button_up_and_go_up_to_volumes_work() {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("C:/Users/Alice"),
            VfsPath::volumes_root(),
            None,
        );
        let _ = state.dispatch(Action::GoUp(PaneId::Left));
        assert_eq!(state.view_model().left.path, VfsPath::from_raw("C:/Users"));
        let _ = state.dispatch(Action::GoUp(PaneId::Left));
        assert_eq!(state.view_model().left.path, VfsPath::from_raw("C:/"));
        let _ = state.dispatch(Action::GoUp(PaneId::Left));
        assert_eq!(state.view_model().left.path, VfsPath::volumes_root());

        let _ = state.dispatch(Action::MouseSideButtonUp {
            pane: PaneId::Left,
            button: MouseSideButton::Back,
        });
        assert_eq!(state.view_model().left.path, VfsPath::from_raw("C:/"));
    }

    #[test]
    fn copy_paste_trash_new_folder_and_undo_effects_are_deterministic() {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("C:/Src"),
            VfsPath::from_raw("C:/Dst"),
            None,
        );
        let _ = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Left,
            tab_id: TabId(1),
            token: LoadToken(1),
            snapshot: sample_snapshot("C:/Src"),
            volume_free_bytes: None,
            volume_total_bytes: None,
        });
        let _ = state.dispatch(Action::ClickRow {
            pane: PaneId::Left,
            row: 3, // beta.rs
            ctrl: false,
            shift: false,
        });
        let _ = state.dispatch(Action::CopySelection(PaneId::Left));
        assert!(state.view_model().toast.is_some());

        let paste_eff = state.dispatch(Action::PasteIntoPane(PaneId::Right));
        assert!(paste_eff.iter().any(|e| matches!(
            e,
            Effect::CopyItems { sources, dest_dir }
                if sources == &[VfsPath::from_raw("C:/Src/beta.rs")]
                    && dest_dir == &VfsPath::from_raw("C:/Dst")
        )));

        let nf_eff = state.dispatch(Action::CreateNewFolder(PaneId::Right));
        assert!(nf_eff.iter().any(|e| matches!(
            e,
            Effect::CreateNewFolder { pane: PaneId::Right, parent }
                if parent == &VfsPath::from_raw("C:/Dst")
        )));

        let trash_eff = state.dispatch(Action::TrashSelection(PaneId::Left));
        assert!(trash_eff
            .iter()
            .any(|e| matches!(e, Effect::TrashItems { .. })));

        assert!(state
            .dispatch(Action::RequestUndo)
            .contains(&Effect::UndoLastOp));
        assert!(state
            .dispatch(Action::RequestRedo)
            .contains(&Effect::RedoLastOp));
    }
}

#[cfg(test)]
mod history_tests;
