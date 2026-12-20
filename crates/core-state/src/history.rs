//! Pure state machine for the Time-Machine-style File History screen.
//!
//! No filesystem or history-engine types cross this boundary: `app-win` turns the durable
//! `core-history` overview into these immutable/lite value objects, then the same reducer also
//! drives offscreen gallery scenarios and unit tests.

use super::{Action, AppState, Effect, FocusTarget, ToastLevel};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryMode {
    #[default]
    Timeline,
    Branches,
    Compare,
}

impl HistoryMode {
    pub const ALL: [Self; 3] = [Self::Timeline, Self::Branches, Self::Compare];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryNoteKind {
    #[default]
    Change,
    Initial,
    RestorePoint,
    Restore,
    AutoRestorePoint,
    Merge,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryBranchKind {
    #[default]
    Main,
    Alternative,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryBusy {
    #[default]
    Loading,
    CreatingPoint,
    PlanningRestore,
    Restoring,
    PlanningMerge,
    Merging,
    PlanningGc,
    Cleaning,
    Recovering,
    SavingCopy,
    Pinning,
    GitWriting,
}

impl HistoryBusy {
    pub const fn blocks_sheet(self) -> bool {
        matches!(
            self,
            Self::Restoring
                | Self::Merging
                | Self::Cleaning
                | Self::Recovering
                | Self::SavingCopy
                | Self::Pinning
                | Self::GitWriting
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryCompareSide {
    #[default]
    From,
    To,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryScrollArea {
    #[default]
    Main,
    Preview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryMergeChoice {
    Clean,
    KeepCurrent,
    TakeOther,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HistoryChangeCounts {
    pub added: u32,
    pub removed: u32,
    pub modified: u32,
    pub renamed: u32,
    pub bytes_added: u64,
    pub bytes_removed: u64,
}

impl HistoryChangeCounts {
    pub fn total(self) -> u32 {
        self.added
            .saturating_add(self.removed)
            .saturating_add(self.modified)
            .saturating_add(self.renamed)
    }

    pub fn is_empty(self) -> bool {
        self.total() == 0
    }
}

#[derive(Debug, Clone, Default)]
pub struct HistoryStorageView {
    pub total_disk_bytes: u64,
    pub content_bytes: u64,
    pub metadata_bytes: u64,
    pub logical_bytes: u64,
    pub saved_bytes: u64,
    pub snapshot_count: usize,
    pub blob_count: usize,
}

impl HistoryStorageView {
    pub fn saved_ratio(&self) -> f32 {
        if self.logical_bytes == 0 {
            return 0.0;
        }
        (self.saved_bytes as f64 / self.logical_bytes as f64).clamp(0.0, 1.0) as f32
    }
}

#[derive(Debug, Clone, Default)]
pub struct HistoryNoteView {
    pub id: u64,
    pub parents: Vec<u64>,
    /// Localized title. Manual custom titles are preserved verbatim from the engine.
    pub title: String,
    /// Short localized explanation under the title (change counts or meaning of a point).
    pub subtitle: String,
    /// Local-time label such as `今天 16:30`.
    pub time_label: String,
    pub created_ms: i64,
    pub kind: HistoryNoteKind,
    pub is_current: bool,
    pub pinned: bool,
    pub restored_from: Option<u64>,
    pub auto_point: Option<u64>,
    pub merged_from: Option<u64>,
    pub counts: HistoryChangeCounts,
}

impl HistoryNoteView {
    pub fn is_manual_point(&self) -> bool {
        self.kind == HistoryNoteKind::RestorePoint
    }

    pub fn has_undo_point(&self) -> bool {
        self.auto_point.is_some()
            && matches!(self.kind, HistoryNoteKind::Restore | HistoryNoteKind::Merge)
    }
}

#[derive(Debug, Clone, Default)]
pub struct HistoryBranchView {
    pub id: u64,
    pub name: String,
    pub kind: HistoryBranchKind,
    pub tip: u64,
    pub created_ms: i64,
}

#[derive(Debug, Clone, Default)]
pub struct HistoryOverview {
    pub root_label: String,
    pub current_branch: u64,
    pub notes: Vec<HistoryNoteView>,
    pub branches: Vec<HistoryBranchView>,
    pub storage: HistoryStorageView,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryFileRow {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryDiffKind {
    Added,
    Removed,
    Modified,
    Renamed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryDiffRow {
    pub kind: Option<HistoryDiffKind>,
    pub path: String,
    pub from_path: Option<String>,
    pub size_before: Option<u64>,
    pub size_after: Option<u64>,
    pub is_dir: bool,
}

impl HistoryDiffRow {
    pub fn left_path(&self) -> &str {
        self.from_path.as_deref().unwrap_or(&self.path)
    }

    pub fn right_path(&self) -> &str {
        &self.path
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryRestorePlanView {
    pub plan_token: String,
    /// Empty for a whole-folder restore; exact selected paths for a single/multi-file recover.
    pub selected_paths: Vec<String>,
    pub target: u64,
    pub target_title: String,
    pub target_time: String,
    pub target_kind: HistoryNoteKind,
    pub target_is_auto_point: bool,
    pub rows: Vec<HistoryDiffRow>,
    pub counts: HistoryChangeCounts,
    pub unchanged: usize,
    pub target_file_count: usize,
    pub target_bytes: u64,
    pub required_bytes: u64,
    pub available_bytes: Option<u64>,
    pub unknown_paths: Vec<String>,
    pub backup_dir: String,
}

impl HistoryRestorePlanView {
    pub fn is_noop(&self) -> bool {
        self.counts.is_empty()
    }

    pub fn is_undo_of_restore(&self) -> bool {
        self.target_is_auto_point
    }

    /// Destructive replace is allowed only when no unknown-fidelity items exist and free space is
    /// known to cover the required writes. Otherwise only save-as is safe.
    pub fn can_replace(&self) -> bool {
        !self.is_noop()
            && self.unknown_paths.is_empty()
            && self
                .available_bytes
                .is_some_and(|available| available >= self.required_bytes)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryMergePlanView {
    pub plan_token: String,
    pub other: u64,
    pub other_title: String,
    pub current_title: String,
    pub rows: Vec<HistoryDiffRow>,
    pub counts: HistoryChangeCounts,
    pub conflicts: Vec<String>,
    pub is_noop: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryStalePreview {
    pub restore_plan: Option<HistoryRestorePlanView>,
    pub merge_plan: Option<HistoryMergePlanView>,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryRecoveryView {
    pub transaction_id: String,
    pub kind: String,
    pub phase: String,
    pub baseline_snapshot: u64,
    pub backup_dir: String,
    pub changes: Vec<HistoryDiffRow>,
    pub retained: Vec<String>,
    pub ambiguous: Vec<String>,
    pub errors: Vec<String>,
}

/// Asynchronous, read-only Git summary shown for existing repositories. Ordinary folders leave
/// this as None. No Git write action is wired from this summary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryGitCommitView {
    pub id_short: String,
    pub summary: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryGitSummary {
    pub branch: Option<String>,
    pub head_short: String,
    pub staged: usize,
    pub unstaged: usize,
    pub untracked: usize,
    pub conflicted: usize,
    pub recent: Vec<HistoryGitCommitView>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HistoryGcPlanView {
    pub reclaimable_bytes: u64,
    pub snapshots: usize,
    pub trees: usize,
    pub blobs: usize,
    pub cleared_undo_links: usize,
    pub forget_undo_links: bool,
}

impl HistoryGcPlanView {
    pub fn is_noop(&self) -> bool {
        self.snapshots == 0 && self.trees == 0 && self.blobs == 0 && self.reclaimable_bytes == 0
    }
}

/// Mutable state for the history sheet. Kept inside `AppState` so async completions can be
/// discarded with a tiny token check and never race the preview target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HistoryTutorialStep {
    #[default]
    PreviewYesterday,
    TryTwoPlans,
    CompareBoth,
    RecoverOne,
    UndoToNow,
}

impl HistoryTutorialStep {
    pub const ALL: [Self; 5] = [
        Self::PreviewYesterday,
        Self::TryTwoPlans,
        Self::CompareBoth,
        Self::RecoverOne,
        Self::UndoToNow,
    ];

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|step| *step == self).unwrap_or(0)
    }

    pub fn next(self) -> Option<Self> {
        Self::ALL.get(self.index() + 1).copied()
    }

    pub fn previous(self) -> Option<Self> {
        self.index()
            .checked_sub(1)
            .and_then(|index| Self::ALL.get(index).copied())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryTutorialState {
    pub step: HistoryTutorialStep,
    pub completed: bool,
    pub result_step: Option<usize>,
}

impl Default for HistoryTutorialState {
    fn default() -> Self {
        Self {
            step: HistoryTutorialStep::PreviewYesterday,
            completed: false,
            result_step: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HistoryUiState {
    pub mode: HistoryMode,
    pub overview: Option<HistoryOverview>,
    pub selected_note: Option<u64>,
    pub preview_folder: String,
    pub preview_rows: Vec<HistoryFileRow>,
    pub preview_total_files: u64,
    pub preview_total_bytes: u64,
    pub preview_loading: bool,
    pub preview_token: u64,
    pub preview_error: Option<String>,
    pub compare_from: Option<u64>,
    pub compare_to: Option<u64>,
    pub compare_rows: Vec<HistoryDiffRow>,
    pub compare_counts: HistoryChangeCounts,
    pub compare_loading: bool,
    pub compare_token: u64,
    pub compare_selection_pending: Option<HistoryCompareSide>,
    pub compare_error: Option<String>,
    pub scroll_px: f32,
    pub preview_scroll_px: f32,
    pub busy: Option<HistoryBusy>,
    pub dialog_error: Option<String>,
    pub restore_plan: Option<HistoryRestorePlanView>,
    pub merge_plan: Option<HistoryMergePlanView>,
    pub gc_plan: Option<HistoryGcPlanView>,
    pub recovery: Option<HistoryRecoveryView>,
    pub git: Option<HistoryGitSummary>,
    pub git_error: Option<String>,
    pub git_loading: bool,
    pub git_write_dialog: bool,
    pub graph_zoom: f32,
    pub graph_pan_x: f32,
    pub graph_pan_y: f32,
    pub graph_folded: bool,
    pub tutorial: Option<HistoryTutorialState>,
    pub loading_error: Option<String>,
}

impl Default for HistoryUiState {
    fn default() -> Self {
        Self {
            mode: HistoryMode::Timeline,
            overview: None,
            selected_note: None,
            preview_folder: String::new(),
            preview_rows: Vec::new(),
            preview_total_files: 0,
            preview_total_bytes: 0,
            preview_loading: false,
            preview_token: 0,
            preview_error: None,
            compare_from: None,
            compare_to: None,
            compare_rows: Vec::new(),
            compare_counts: HistoryChangeCounts::default(),
            compare_loading: false,
            compare_token: 0,
            compare_selection_pending: None,
            compare_error: None,
            scroll_px: 0.0,
            preview_scroll_px: 0.0,
            busy: None,
            dialog_error: None,
            restore_plan: None,
            merge_plan: None,
            gc_plan: None,
            recovery: None,
            git: None,
            git_error: None,
            git_loading: false,
            git_write_dialog: false,
            graph_zoom: 1.0,
            graph_pan_x: 0.0,
            graph_pan_y: 0.0,
            graph_folded: false,
            tutorial: None,
            loading_error: None,
        }
    }
}

impl HistoryUiState {
    pub fn note(&self, id: u64) -> Option<&HistoryNoteView> {
        self.overview
            .as_ref()?
            .notes
            .iter()
            .find(|note| note.id == id)
    }

    pub fn selected(&self) -> Option<&HistoryNoteView> {
        self.note(self.selected_note?)
    }

    pub fn current(&self) -> Option<&HistoryNoteView> {
        let overview = self.overview.as_ref()?;
        let branch = overview
            .branches
            .iter()
            .find(|branch| branch.id == overview.current_branch)?;
        self.note(branch.tip)
    }

    pub fn current_branch(&self) -> Option<&HistoryBranchView> {
        let overview = self.overview.as_ref()?;
        overview
            .branches
            .iter()
            .find(|branch| branch.id == overview.current_branch)
    }

    pub fn active_chain(&self, tip: u64) -> Vec<u64> {
        let Some(history) = &self.overview else {
            return Vec::new();
        };
        let mut parents: std::collections::HashMap<_, _> = history
            .notes
            .iter()
            .map(|note| (note.id, note.parents.first().copied()))
            .collect();
        let mut chain = Vec::new();
        let mut cursor = Some(tip);
        while let Some(id) = cursor {
            let Some(parent) = parents.remove(&id) else {
                break;
            };
            chain.push(id);
            cursor = parent;
        }
        chain
    }

    pub fn active_parent(&self, id: u64) -> Option<u64> {
        self.note(id)?.parents.first().copied()
    }

    pub fn chronological_ids(&self) -> Vec<u64> {
        let Some(overview) = &self.overview else {
            return Vec::new();
        };
        let mut notes: Vec<&HistoryNoteView> = overview.notes.iter().collect();
        notes.sort_by_key(|note| (note.created_ms, note.id));
        notes.iter().map(|note| note.id).collect()
    }

    pub fn active_chain_chronological(&self) -> Vec<u64> {
        let Some(current) = self.current() else {
            return Vec::new();
        };
        let mut chain = self.active_chain(current.id);
        chain.reverse();
        chain
    }

    pub fn display_note_time(&self, id: u64) -> String {
        self.note(id)
            .map(|note| format!("{} · {}", note.time_label, note.title))
            .unwrap_or_default()
    }

    pub fn compare_label(&self, side: HistoryCompareSide) -> Option<&HistoryNoteView> {
        let id = match side {
            HistoryCompareSide::From => self.compare_from?,
            HistoryCompareSide::To => self.compare_to?,
        };
        self.note(id)
    }

    pub fn has_blocking_dialog(&self) -> bool {
        self.restore_plan.is_some() || self.merge_plan.is_some() || self.gc_plan.is_some()
    }
}

impl AppState {
    pub fn history(&self) -> Option<&HistoryUiState> {
        self.history.as_ref()
    }

    pub fn history_open(&self) -> bool {
        self.history.is_some()
    }

    pub(crate) fn dispatch_history_action(&mut self, action: Action) -> Vec<Effect> {
        let mut effects = Vec::new();
        match action {
            Action::OpenHistory => {
                if self.compare.as_ref().is_some_and(|ui| ui.phase.is_busy()) {
                    return effects;
                }
                let opening = self.history.is_none();
                self.clear_transient_overlays();
                self.pending_delete = None;
                if opening {
                    self.compare = None;
                    let mut closed =
                        self.dispatch(Action::Assistant(super::AssistantAction::Close));
                    effects.append(&mut closed);
                    let ui = HistoryUiState {
                        busy: Some(HistoryBusy::Loading),
                        ..HistoryUiState::default()
                    };
                    self.history = Some(ui);
                    self.focus = FocusTarget::ModalDialog;
                    effects.push(Effect::HistoryLoadOverview);
                }
                effects.push(Effect::InvalidateUi);
            }
            Action::CloseHistory => {
                if let Some(ui) = &self.history {
                    if ui.busy.is_some_and(HistoryBusy::blocks_sheet) {
                        // Destructive work already confirmed cannot be dismissed midway.
                        return effects;
                    }
                }
                self.history = None;
                self.focus = FocusTarget::FileList(self.active_pane);
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryOverviewLoaded(overview) => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                ui.loading_error = None;
                ui.busy = None;
                ui.dialog_error = None;
                let tip = overview
                    .branches
                    .iter()
                    .find(|branch| branch.id == overview.current_branch)
                    .map(|branch| branch.tip);
                ui.overview = Some(*overview);
                ui.selected_note = tip;
                ui.preview_folder.clear();
                ui.preview_rows.clear();
                ui.preview_total_files = 0;
                ui.preview_total_bytes = 0;
                ui.preview_error = None;
                ui.scroll_px = 0.0;
                ui.preview_scroll_px = 0.0;
                ui.restore_plan = None;
                ui.merge_plan = None;
                ui.gc_plan = None;
                ui.recovery = None;
                ui.git = None;
                ui.git_error = None;
                ui.git_loading = true;
                ui.git_write_dialog = false;
                // Keep compare choices coherent when a branch changed after an operation.
                ui.compare_from = tip.and_then(|id| ui.active_parent(id));
                ui.compare_to = tip;
                if let Some(id) = tip {
                    ui.preview_loading = true;
                    ui.preview_token = ui.preview_token.saturating_add(1);
                    let token = ui.preview_token;
                    effects.push(Effect::HistoryLoadPreview {
                        snapshot_id: id,
                        folder: String::new(),
                        token,
                    });
                }
                if ui.mode == HistoryMode::Compare {
                    effects.extend(Self::queue_history_compare(ui));
                }
                effects.push(Effect::HistoryGitProbe);
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryGitProbeFinished { summary, error } => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                ui.git_loading = false;
                ui.git = summary.map(|summary| *summary);
                ui.git_error = error;
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryOpenGitActions => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy.is_none() && ui.git.is_some() {
                    ui.git_write_dialog = true;
                    effects.push(Effect::InvalidateUi);
                }
            }
            Action::HistoryGitStageAll => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy.is_some() || !ui.git_write_dialog {
                    return effects;
                }
                let Some(git) = ui.git.as_ref() else {
                    return effects;
                };
                if git.conflicted == 0 && git.unstaged + git.untracked > 0 {
                    ui.busy = Some(HistoryBusy::GitWriting);
                    effects.push(Effect::HistoryGitStageAll);
                    effects.push(Effect::InvalidateUi);
                }
            }
            Action::HistoryGitUnstageAll => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy.is_some() || !ui.git_write_dialog {
                    return effects;
                }
                let Some(git) = ui.git.as_ref() else {
                    return effects;
                };
                if git.conflicted == 0 && git.staged > 0 {
                    ui.busy = Some(HistoryBusy::GitWriting);
                    effects.push(Effect::HistoryGitUnstageAll);
                    effects.push(Effect::InvalidateUi);
                }
            }
            Action::HistoryGraphZoom { delta } => {
                if let Some(ui) = self.history.as_mut() {
                    if ui.mode == HistoryMode::Branches && ui.busy.is_none() {
                        ui.graph_zoom = (ui.graph_zoom + delta).clamp(0.65, 1.8);
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }
            Action::HistoryGraphPan { dx, dy } => {
                if let Some(ui) = self.history.as_mut() {
                    if ui.mode == HistoryMode::Branches && ui.busy.is_none() {
                        ui.graph_pan_x = (ui.graph_pan_x + dx).clamp(-900.0, 900.0);
                        ui.graph_pan_y = (ui.graph_pan_y + dy).clamp(-900.0, 900.0);
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }
            Action::HistoryGraphFit => {
                if let Some(ui) = self.history.as_mut() {
                    if ui.mode == HistoryMode::Branches && ui.busy.is_none() {
                        ui.graph_zoom = 1.0;
                        ui.graph_pan_x = 0.0;
                        ui.graph_pan_y = 0.0;
                        ui.scroll_px = 0.0;
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }
            Action::HistoryGraphToggleFold => {
                if let Some(ui) = self.history.as_mut() {
                    if ui.mode == HistoryMode::Branches && ui.busy.is_none() {
                        ui.graph_folded = !ui.graph_folded;
                        ui.graph_pan_x = 0.0;
                        ui.graph_pan_y = 0.0;
                        ui.scroll_px = 0.0;
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }
            Action::HistoryGraphLocateCurrent => {
                let target = self.history.as_ref().and_then(|ui| {
                    (ui.mode == HistoryMode::Branches && ui.busy.is_none())
                        .then(|| ui.current().map(|note| note.id))
                        .flatten()
                });
                if let Some(id) = target {
                    if let Some(ui) = self.history.as_mut() {
                        ui.graph_pan_x = 0.0;
                        ui.graph_pan_y = 0.0;
                        ui.scroll_px = 0.0;
                    }
                    if self.history.as_ref().and_then(|ui| ui.selected_note) != Some(id) {
                        return self.dispatch_history_action(Action::HistorySelectNote(id));
                    }
                    effects.push(Effect::InvalidateUi);
                }
            }
            Action::HistoryGraphSelectNeighbor { delta } => {
                let next = self.history.as_ref().and_then(|ui| {
                    if ui.mode != HistoryMode::Branches || ui.busy.is_some() {
                        return None;
                    }
                    let overview = ui.overview.as_ref()?;
                    let mainline = ui.graph_folded.then(|| {
                        ui.current()
                            .map(|n| ui.active_chain(n.id))
                            .unwrap_or_default()
                            .into_iter()
                            .collect::<std::collections::HashSet<_>>()
                    });
                    let mut notes: Vec<(i64, u64)> = overview
                        .notes
                        .iter()
                        .filter(|note| {
                            mainline
                                .as_ref()
                                .map_or(true, |chain| chain.contains(&note.id))
                        })
                        .map(|note| (note.created_ms, note.id))
                        .collect();
                    notes.sort_unstable();
                    if notes.is_empty() {
                        return None;
                    }
                    let current = ui
                        .selected_note
                        .and_then(|selected| notes.iter().position(|(_, id)| *id == selected))
                        .unwrap_or(notes.len() - 1) as i64;
                    let index = (current + delta).clamp(0, notes.len() as i64 - 1) as usize;
                    Some(notes[index].1)
                });
                if let Some(id) = next {
                    if self.history.as_ref().and_then(|ui| ui.selected_note) != Some(id) {
                        if let Some(ui) = self.history.as_mut() {
                            ui.graph_pan_x = 0.0;
                            ui.graph_pan_y = 0.0;
                            ui.scroll_px = 0.0;
                        }
                        return self.dispatch_history_action(Action::HistorySelectNote(id));
                    }
                }
            }
            Action::HistoryTutorialStart => {
                if self.history.is_none() {
                    self.history = Some(HistoryUiState::default());
                }
                if let Some(ui) = self.history.as_mut() {
                    if ui.busy.is_some() || ui.has_blocking_dialog() || ui.git_write_dialog {
                        return effects;
                    }
                    ui.tutorial = Some(HistoryTutorialState::default());
                    effects.push(Effect::InvalidateUi);
                }
            }
            Action::HistoryTutorialAdvance => {
                if let Some(tutorial) = self.history.as_mut().and_then(|ui| ui.tutorial.as_mut()) {
                    if !tutorial.completed {
                        let previous = tutorial.step.index();
                        tutorial.result_step = Some(previous);
                        if let Some(next) = tutorial.step.next() {
                            tutorial.step = next;
                        } else {
                            tutorial.completed = true;
                        }
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }
            Action::HistoryTutorialBack => {
                if let Some(tutorial) = self.history.as_mut().and_then(|ui| ui.tutorial.as_mut()) {
                    if tutorial.completed {
                        tutorial.completed = false;
                        tutorial.step = HistoryTutorialStep::UndoToNow;
                        tutorial.result_step = None;
                        effects.push(Effect::InvalidateUi);
                    } else if let Some(previous) = tutorial.step.previous() {
                        tutorial.step = previous;
                        tutorial.result_step = None;
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }
            Action::HistoryTutorialReset => {
                if let Some(ui) = self.history.as_mut() {
                    if ui.tutorial.is_some() {
                        ui.tutorial = Some(HistoryTutorialState::default());
                        ui.mode = HistoryMode::Branches;
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }
            Action::HistoryTutorialExit => {
                if let Some(ui) = self.history.as_mut() {
                    ui.tutorial = None;
                    if ui.overview.is_none() {
                        self.history = None;
                    }
                    effects.push(Effect::InvalidateUi);
                }
            }
            Action::HistoryLoadFailed(message) => {
                if let Some(ui) = self.history.as_mut() {
                    ui.busy = None;
                    ui.loading_error = Some(message.clone());
                }
                self.toast = Some(super::ToastMessage {
                    level: ToastLevel::Error,
                    text: format!("File history unavailable: {message}"),
                });
                effects.push(Effect::InvalidateUi);
            }
            Action::SetHistoryMode(mode) => {
                if let Some(ui) = self.history.as_mut() {
                    if ui.busy.is_some() || ui.overview.is_none() {
                        return effects;
                    }
                    ui.mode = mode;
                    ui.scroll_px = 0.0;
                    if mode == HistoryMode::Compare {
                        let current = ui.current().map(|note| note.id);
                        ui.compare_to = current;
                        if ui.compare_from.is_none()
                            || ui.compare_from == current
                            || ui.compare_from.is_some_and(|id| ui.note(id).is_none())
                        {
                            ui.compare_from =
                                current.and_then(|id| ui.active_parent(id)).or(current);
                        }
                        effects.extend(Self::queue_history_compare(ui));
                    }
                    effects.push(Effect::InvalidateUi);
                }
            }
            Action::HistorySelectNote(id) => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy.is_some() || ui.note(id).is_none() {
                    return effects;
                }
                ui.selected_note = Some(id);
                ui.preview_folder.clear();
                ui.preview_rows.clear();
                ui.preview_total_files = 0;
                ui.preview_total_bytes = 0;
                ui.preview_error = None;
                ui.preview_scroll_px = 0.0;
                ui.preview_loading = true;
                ui.preview_token = ui.preview_token.saturating_add(1);
                let token = ui.preview_token;
                effects.push(Effect::HistoryLoadPreview {
                    snapshot_id: id,
                    folder: String::new(),
                    token,
                });
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryPreviewLoaded {
                snapshot_id,
                folder,
                token,
                rows,
                total_files,
                total_bytes,
            } => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if token != ui.preview_token
                    || ui.selected_note != Some(snapshot_id)
                    || ui.preview_folder != folder
                {
                    return effects;
                }
                ui.preview_loading = false;
                ui.preview_error = None;
                ui.preview_rows = rows;
                ui.preview_total_files = total_files;
                ui.preview_total_bytes = total_bytes;
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryPreviewFailed { token, message } => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if token != ui.preview_token {
                    return effects;
                }
                ui.preview_loading = false;
                ui.preview_error = Some(message);
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryOpenFolder(folder) => {
                if let Some(ui) = self.history.as_mut() {
                    if ui.busy.is_some() || ui.overview.is_none() {
                        return effects;
                    }
                    let Some(snapshot_id) = ui.selected_note else {
                        return effects;
                    };
                    ui.preview_folder = folder.clone();
                    ui.preview_rows.clear();
                    ui.preview_error = None;
                    ui.preview_scroll_px = 0.0;
                    ui.preview_loading = true;
                    ui.preview_token = ui.preview_token.saturating_add(1);
                    let token = ui.preview_token;
                    effects.push(Effect::HistoryLoadPreview {
                        snapshot_id,
                        folder,
                        token,
                    });
                    effects.push(Effect::InvalidateUi);
                }
            }
            Action::HistoryPreviewParent => {
                if let Some(ui) = self.history.as_mut() {
                    if ui.preview_folder.is_empty() || ui.busy.is_some() {
                        return effects;
                    }
                    let Some(snapshot_id) = ui.selected_note else {
                        return effects;
                    };
                    let parent = ui
                        .preview_folder
                        .rsplit_once('/')
                        .map_or(String::new(), |(parent, _)| parent.to_owned());
                    ui.preview_folder = parent.clone();
                    ui.preview_rows.clear();
                    ui.preview_error = None;
                    ui.preview_scroll_px = 0.0;
                    ui.preview_loading = true;
                    ui.preview_token = ui.preview_token.saturating_add(1);
                    let token = ui.preview_token;
                    effects.push(Effect::HistoryLoadPreview {
                        snapshot_id,
                        folder: parent,
                        token,
                    });
                    effects.push(Effect::InvalidateUi);
                }
            }
            Action::HistoryCompareWithCurrent => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy.is_some() {
                    return effects;
                }
                let Some(current) = ui.current().map(|note| note.id) else {
                    return effects;
                };
                let selected = ui.selected_note.unwrap_or(current);
                let from = if selected != current {
                    selected
                } else {
                    ui.active_parent(current).unwrap_or(current)
                };
                ui.mode = HistoryMode::Compare;
                ui.compare_from = Some(from);
                ui.compare_to = Some(current);
                ui.scroll_px = 0.0;
                effects.extend(Self::queue_history_compare(ui));
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryCompareStep { side, delta } => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy.is_some() || delta == 0 {
                    return effects;
                }
                let ids = ui.chronological_ids();
                if ids.is_empty() {
                    return effects;
                }
                let current = match side {
                    HistoryCompareSide::From => ui.compare_from,
                    HistoryCompareSide::To => ui.compare_to,
                };
                let idx = current
                    .and_then(|id| ids.iter().position(|&item| item == id))
                    .unwrap_or(if delta > 0 { 0 } else { ids.len() - 1 });
                let next =
                    (idx as isize + delta as isize).clamp(0, (ids.len() - 1) as isize) as usize;
                let chosen = ids[next];
                match side {
                    HistoryCompareSide::From => ui.compare_from = Some(chosen),
                    HistoryCompareSide::To => ui.compare_to = Some(chosen),
                }
                ui.scroll_px = 0.0;
                effects.extend(Self::queue_history_compare(ui));
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryCompareSwap => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy.is_some() {
                    return effects;
                }
                std::mem::swap(&mut ui.compare_from, &mut ui.compare_to);
                effects.extend(Self::queue_history_compare(ui));
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryCompareLoaded {
                token,
                rows,
                counts,
                from,
                to,
            } => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if token != ui.compare_token
                    || ui.compare_from != Some(from)
                    || ui.compare_to != Some(to)
                {
                    return effects;
                }
                ui.compare_loading = false;
                ui.compare_selection_pending = None;
                ui.compare_error = None;
                ui.compare_rows = rows;
                ui.compare_counts = counts;
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryCompareFailed { token, message } => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if token != ui.compare_token {
                    return effects;
                }
                ui.compare_loading = false;
                ui.compare_selection_pending = None;
                ui.compare_error = Some(message);
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryRequestRestore { target } => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy.is_some() || ui.overview.is_none() {
                    return effects;
                }
                if ui.note(target).is_none() {
                    return effects;
                }
                if ui.note(target).is_some_and(|note| note.is_current) {
                    self.toast = Some(super::ToastMessage {
                        level: ToastLevel::Info,
                        text: "You are already at this state".into(),
                    });
                    effects.push(Effect::InvalidateUi);
                    return effects;
                }
                ui.restore_plan = None;
                ui.merge_plan = None;
                ui.gc_plan = None;
                ui.dialog_error = None;
                ui.busy = Some(HistoryBusy::PlanningRestore);
                effects.push(Effect::HistoryPlanRestore { target });
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryRequestRestorePath { target, path } => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy.is_some() || ui.overview.is_none() {
                    return effects;
                }
                let Some(note) = ui.note(target) else {
                    return effects;
                };
                if note.is_current {
                    self.toast = Some(super::ToastMessage {
                        level: ToastLevel::Info,
                        text: "You are already at this state".into(),
                    });
                    effects.push(Effect::InvalidateUi);
                    return effects;
                }
                ui.restore_plan = None;
                ui.merge_plan = None;
                ui.gc_plan = None;
                ui.dialog_error = None;
                ui.busy = Some(HistoryBusy::PlanningRestore);
                effects.push(Effect::HistoryPlanRestorePath {
                    target,
                    path: path.clone(),
                });
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryRestorePlanReady(plan) => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy != Some(HistoryBusy::PlanningRestore) {
                    return effects;
                }
                ui.busy = None;
                ui.restore_plan = Some(*plan);
                ui.dialog_error = None;
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryConfirmRestore => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                let Some(plan) = ui.restore_plan.clone() else {
                    return effects;
                };
                if ui.busy.is_some() || !plan.can_replace() {
                    return effects;
                }
                ui.busy = Some(HistoryBusy::Restoring);
                ui.dialog_error = None;
                effects.push(Effect::HistoryRestore {
                    target: plan.target,
                    plan_token: plan.plan_token.clone(),
                });
                effects.push(Effect::InvalidateUi);
            }
            Action::HistorySaveAs => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                let Some(plan) = ui.restore_plan.clone() else {
                    return effects;
                };
                if ui.busy.is_some() {
                    return effects;
                }
                ui.busy = Some(HistoryBusy::SavingCopy);
                ui.dialog_error = None;
                effects.push(Effect::HistorySaveAs {
                    target: plan.target,
                });
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryTogglePin { snapshot_id } => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy.is_some() {
                    return effects;
                }
                let Some(note) = ui.note(snapshot_id) else {
                    return effects;
                };
                let pinned = !note.pinned;
                ui.busy = Some(HistoryBusy::Pinning);
                effects.push(Effect::HistoryTogglePin {
                    snapshot_id,
                    pinned,
                });
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryPinStateUpdated {
                snapshot_id,
                pinned,
            } => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if let Some(note) = ui.overview.as_mut().and_then(|overview| {
                    overview
                        .notes
                        .iter_mut()
                        .find(|note| note.id == snapshot_id)
                }) {
                    note.pinned = pinned;
                }
                ui.busy = None;
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryRequestUndo { target } => {
                // Undo is simply another previewed restore to the stored automatic point.
                return self.dispatch_history_action(Action::HistoryRequestRestore { target });
            }
            Action::HistoryReturnToNow => {
                let current = self.history.as_ref().and_then(|ui| {
                    if ui.busy.is_some() {
                        None
                    } else {
                        ui.current().map(|note| note.id)
                    }
                });
                if let Some(id) = current {
                    if self.history.as_ref().and_then(|ui| ui.selected_note) != Some(id) {
                        return self.dispatch_history_action(Action::HistorySelectNote(id));
                    }
                }
            }
            Action::HistoryRequestCreatePoint => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy.is_some() || ui.overview.is_none() {
                    return effects;
                }
                ui.busy = Some(HistoryBusy::CreatingPoint);
                ui.dialog_error = None;
                effects.push(Effect::HistoryCreateRestorePoint);
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryRequestMerge { other } => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy.is_some() || ui.overview.is_none() {
                    return effects;
                }
                let Some(current) = ui.current().map(|note| note.id) else {
                    return effects;
                };
                if other == current || ui.note(other).is_none() {
                    return effects;
                }
                ui.restore_plan = None;
                ui.merge_plan = None;
                ui.gc_plan = None;
                ui.dialog_error = None;
                ui.busy = Some(HistoryBusy::PlanningMerge);
                effects.push(Effect::HistoryPlanMerge { other });
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryMergePlanReady(plan) => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy != Some(HistoryBusy::PlanningMerge) {
                    return effects;
                }
                ui.busy = None;
                ui.merge_plan = Some(*plan);
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryConfirmMerge { policy } => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                let Some(plan) = ui.merge_plan.clone() else {
                    return effects;
                };
                if ui.busy.is_some() || plan.is_noop {
                    return effects;
                }
                if !plan.conflicts.is_empty() && matches!(policy, HistoryMergeChoice::Clean) {
                    return effects;
                }
                ui.busy = Some(HistoryBusy::Merging);
                ui.dialog_error = None;
                effects.push(Effect::HistoryMerge {
                    other: plan.other,
                    policy,
                    plan_token: plan.plan_token.clone(),
                });
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryRequestGc => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy.is_some() || ui.overview.is_none() {
                    return effects;
                }
                ui.restore_plan = None;
                ui.merge_plan = None;
                ui.gc_plan = None;
                ui.dialog_error = None;
                ui.busy = Some(HistoryBusy::PlanningGc);
                effects.push(Effect::HistoryPlanGc {
                    forget_undo_links: false,
                });
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryToggleGcForgetLinks => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                let Some(plan) = ui.gc_plan.as_ref() else {
                    return effects;
                };
                if ui.busy.is_some() {
                    return effects;
                }
                let forget_undo_links = !plan.forget_undo_links;
                ui.gc_plan = None;
                ui.busy = Some(HistoryBusy::PlanningGc);
                effects.push(Effect::HistoryPlanGc { forget_undo_links });
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryGcPlanReady(plan) => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.busy != Some(HistoryBusy::PlanningGc) {
                    return effects;
                }
                ui.busy = None;
                ui.gc_plan = Some(*plan);
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryConfirmGc => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                let Some(plan) = ui.gc_plan.clone() else {
                    return effects;
                };
                if ui.busy.is_some() || plan.is_noop() {
                    return effects;
                }
                ui.busy = Some(HistoryBusy::Cleaning);
                effects.push(Effect::HistoryGc {
                    forget_undo_links: plan.forget_undo_links,
                });
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryCancelDialog => {
                if let Some(ui) = self.history.as_mut() {
                    if ui.busy.is_some_and(HistoryBusy::blocks_sheet) {
                        return effects;
                    }
                    let had_dialog = ui.restore_plan.take().is_some()
                        | ui.merge_plan.take().is_some()
                        | ui.gc_plan.take().is_some()
                        | ui.git_write_dialog;
                    ui.git_write_dialog = false;
                    let had_busy = ui.busy.take().is_some();
                    ui.dialog_error = None;
                    if had_dialog || had_busy {
                        effects.push(Effect::InvalidateUi);
                    }
                }
            }
            Action::HistoryPreviewFolderTyped(ch) => {
                // Reserved for a future folder filter; intentionally a no-op so stray text
                // cannot mutate the watched folder from the history sheet.
                let _ = ch;
            }
            Action::HistoryOperationFinished { level, message } => {
                if let Some(ui) = self.history.as_mut() {
                    ui.busy = None;
                    ui.dialog_error = None;
                    ui.restore_plan = None;
                    ui.merge_plan = None;
                    ui.gc_plan = None;
                    ui.compare_selection_pending = None;
                    ui.git_write_dialog = false;
                    self.toast = Some(super::ToastMessage {
                        level,
                        text: message,
                    });
                }
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryStalePreview(preview) => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if !matches!(ui.busy, Some(HistoryBusy::Restoring | HistoryBusy::Merging)) {
                    return effects;
                }
                ui.busy = None;
                if let Some(plan) = preview.restore_plan.clone() {
                    ui.restore_plan = Some(plan);
                    ui.merge_plan = None;
                }
                if let Some(plan) = preview.merge_plan.clone() {
                    ui.merge_plan = Some(plan);
                    ui.restore_plan = None;
                }
                self.toast = Some(super::ToastMessage {
                    level: ToastLevel::Warning,
                    text: preview.message.clone(),
                });
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryRecoveryViewLoaded(view) => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                ui.recovery = Some(*view);
                ui.busy = None;
                ui.loading_error = None;
                ui.dialog_error = None;
                ui.restore_plan = None;
                ui.merge_plan = None;
                ui.gc_plan = None;
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryRecoveryRetry => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.recovery.is_none() || ui.busy.is_some() {
                    return effects;
                }
                ui.busy = Some(HistoryBusy::Recovering);
                effects.push(Effect::HistoryRetryRecovery);
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryRecoveryAccept => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.recovery.is_none() || ui.busy.is_some() {
                    return effects;
                }
                ui.busy = Some(HistoryBusy::Recovering);
                effects.push(Effect::HistoryAcceptRecovery);
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryRecoveryExport => {
                let Some(ui) = self.history.as_mut() else {
                    return effects;
                };
                if ui.recovery.is_none() || ui.busy.is_some() {
                    return effects;
                }
                ui.busy = Some(HistoryBusy::Recovering);
                effects.push(Effect::HistoryExportRecovery);
                effects.push(Effect::InvalidateUi);
            }
            Action::HistoryScrollBy {
                area,
                delta_px,
                viewport_height_px,
                content_height_px,
            } => {
                if let Some(ui) = self.history.as_mut() {
                    let max = (content_height_px - viewport_height_px).max(0.0);
                    match area {
                        HistoryScrollArea::Preview => {
                            ui.preview_scroll_px =
                                (ui.preview_scroll_px + delta_px).clamp(0.0, max);
                        }
                        HistoryScrollArea::Main => {
                            ui.scroll_px = (ui.scroll_px + delta_px).clamp(0.0, max);
                        }
                    }
                    effects.push(Effect::InvalidateUi);
                }
            }
            _ => {}
        }
        effects
    }

    fn queue_history_compare(ui: &mut HistoryUiState) -> Vec<Effect> {
        let (Some(from), Some(to)) = (ui.compare_from, ui.compare_to) else {
            return Vec::new();
        };
        if ui.note(from).is_none() || ui.note(to).is_none() {
            return Vec::new();
        }
        ui.compare_loading = true;
        ui.compare_error = None;
        ui.compare_rows.clear();
        ui.compare_counts = HistoryChangeCounts::default();
        ui.compare_token = ui.compare_token.saturating_add(1);
        vec![Effect::HistoryLoadCompare {
            token: ui.compare_token,
            from,
            to,
        }]
    }
}

/// Returns true for every action handled by the history reducer. This keeps the history
/// interactions testable in isolation and prevents them leaking into the normal file browser.
pub(crate) fn is_history_action(action: &Action) -> bool {
    matches!(
        action,
        Action::OpenHistory
            | Action::CloseHistory
            | Action::HistoryOverviewLoaded(_)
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
            | Action::HistoryScrollBy { .. }
    )
}
