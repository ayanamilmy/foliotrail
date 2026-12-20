//! Pure state machine for the dual-pane compare / non-overwriting merge sheet.
//!
//! The shell converts core-ops' structured report and plan preview into these lite value
//! objects. No filesystem, hashing or journal logic lives in this crate.

use super::{Action, AppState, Effect, FocusTarget, PaneId};
use core_model::{VfsPath, VfsScheme};

/// Number of filtered compare rows shown on one page of the sheet.
pub const COMPARE_PAGE_SIZE: usize = 8;
/// Number of merge-plan conflict / rename detail lines shown per page.
pub const COMPARE_PLAN_PAGE_SIZE: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompareCategory {
    Same,
    Relocated,
    Different,
    Missing,
    Unknown,
}

impl CompareCategory {
    pub const ALL: [Self; 5] = [
        Self::Same,
        Self::Relocated,
        Self::Different,
        Self::Missing,
        Self::Unknown,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompareSide {
    Source,
    Target,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareUnknown {
    SameIdentity,
    TargetNotFile,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompareCounts {
    pub total: usize,
    pub same: usize,
    pub relocated: usize,
    pub different: usize,
    pub missing: usize,
    pub unknown: usize,
}

impl CompareCounts {
    pub fn matched(self) -> usize {
        self.same.saturating_add(self.relocated)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareRowView {
    /// Relative path inside the source root.
    pub path: String,
    pub category: CompareCategory,
    /// Same-relative-path target entry (for `Different` / `Unknown`) or the deterministically
    /// first independent content match (for `Same` / `Relocated`).
    pub target: Option<String>,
    pub other_matches: Vec<String>,
    pub other_match_count: usize,
    pub unknown: Option<CompareUnknown>,
    pub same_identity: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareSharedTarget {
    pub target: String,
    pub sources: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareResultView {
    pub rows: Vec<CompareRowView>,
    pub counts: CompareCounts,
    pub shared_targets: Vec<CompareSharedTarget>,
}

impl CompareResultView {
    /// Returns raw row indexes after applying the "not found by content" filter and an
    /// optional category tab.
    pub fn filtered_rows(
        &self,
        unmatched_only: bool,
        category: Option<CompareCategory>,
    ) -> Vec<usize> {
        // Only change presentation order. Selections and detail views retain the
        // original report indices, including when switching between filters.
        if !unmatched_only && category.is_none() {
            let indices = 0..self.rows.len();
            let matched = |i: &usize| {
                matches!(
                    self.rows[*i].category,
                    CompareCategory::Same | CompareCategory::Relocated
                )
            };
            return indices
                .clone()
                .filter(|i| !matched(i))
                .chain(indices.filter(matched))
                .collect();
        }
        self.rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                let category_ok = category.map_or(true, |wanted| wanted == row.category);
                let content_ok = !unmatched_only
                    || !matches!(
                        row.category,
                        CompareCategory::Same | CompareCategory::Relocated
                    );
                category_ok && content_ok
            })
            .map(|(index, _)| index)
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComparePlanConflictKind {
    Identical,
    Case,
    Different,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComparePlanConflictView {
    pub kind: ComparePlanConflictKind,
    pub source: String,
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComparePlanRenameView {
    pub source_root: String,
    pub source: String,
    pub output: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComparePlanView {
    /// Brand-new output directory the plan will publish.
    pub target: String,
    /// Sum of the bytes the plan will write.
    pub bytes: u64,
    pub free_bytes: u64,
    pub file_count: usize,
    pub dir_count: usize,
    pub output_count: usize,
    /// Outputs that coalesce more than one source reference (same path + same content).
    pub duplicate_outputs: usize,
    pub conflicts: Vec<ComparePlanConflictView>,
    pub renamed: Vec<ComparePlanRenameView>,
}

impl ComparePlanView {
    pub fn conflicts_of(&self, kind: ComparePlanConflictKind) -> usize {
        self.conflicts
            .iter()
            .filter(|item| item.kind == kind)
            .count()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComparePhase {
    Ready,
    Blocked,
    Scanning,
    Result,
    ScanFailed,
    ScanCancelled,
    Planning,
    PlanReady,
    PlanFailed,
    PlanCancelled,
    Merging,
    MergeCancelling,
    Merged,
    MergeFailed,
    MergeCancelled,
}

impl ComparePhase {
    pub fn is_busy(self) -> bool {
        matches!(
            self,
            Self::Scanning | Self::Planning | Self::Merging | Self::MergeCancelling
        )
    }

    pub fn is_merge_busy(self) -> bool {
        matches!(self, Self::Merging | Self::MergeCancelling)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareProgressStage {
    Source,
    Target,
    Plan,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareBlockReason {
    SinglePane,
    MissingRoot,
    NotLocal,
    Same,
    Nested,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompareProgressView {
    pub stage: Option<CompareProgressStage>,
    pub entries: usize,
}

/// Shell-facing side effects for compare / merge background jobs. Every completion carries
/// the token of the job that produced it; the reducer drops replies for stale tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompareEffect {
    Scan {
        token: u64,
        source_root: String,
        target_root: String,
    },
    Plan {
        token: u64,
        target: String,
        roots: Vec<String>,
    },
    Merge {
        token: u64,
        plan_token: u64,
    },
    Cancel {
        token: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompareAction {
    Open,
    Close,
    Escape,
    Swap,
    StartScan,
    CancelScan,
    Progress {
        token: u64,
        stage: CompareProgressStage,
        entries: usize,
    },
    ScanReady {
        token: u64,
        result: CompareResultView,
    },
    ScanFailed {
        token: u64,
        message: String,
    },
    ScanCancelled {
        token: u64,
    },
    SetFilterUnmatched(bool),
    ToggleFilterUnmatched,
    SelectCategory(Option<CompareCategory>),
    SelectRow(usize),
    Page(i32),
    PlanPage(i32),
    SetOutput(String),
    StartPlan,
    CancelPlan,
    PlanReady {
        token: u64,
        plan: ComparePlanView,
    },
    PlanFailed {
        token: u64,
        message: String,
    },
    PlanCancelled {
        token: u64,
    },
    ConfirmMerge,
    CancelMerge,
    MergeProgress {
        token: u64,
        bytes: u64,
    },
    MergeSucceeded {
        token: u64,
        bytes: u64,
    },
    MergeCancelled {
        token: u64,
    },
    MergeFailed {
        token: u64,
        message: String,
    },
    Locate(CompareSide),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompareUiState {
    pub phase: ComparePhase,
    /// Pane that currently holds the source side of the question. Initially `Left`.
    pub source_pane: PaneId,
    pub source_root: String,
    pub target_root: String,
    pub block_reason: Option<CompareBlockReason>,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub scan_token: u64,
    pub plan_token: u64,
    pub merge_token: u64,
    pub result: Option<CompareResultView>,
    pub progress: CompareProgressView,
    pub merge_bytes: u64,
    pub plan: Option<ComparePlanView>,
    pub filter_unmatched: bool,
    pub category: Option<CompareCategory>,
    /// Raw index into `result.rows`.
    pub selected_row: Option<usize>,
    pub page: usize,
    /// Page inside the reviewed plan's conflict / rename detail list.
    pub plan_page: usize,
    pub output_path: String,
    token_seq: u64,
}

impl CompareUiState {
    pub fn filtered_rows(&self) -> Vec<usize> {
        self.result
            .as_ref()
            .map(|result| result.filtered_rows(self.filter_unmatched, self.category))
            .unwrap_or_default()
    }

    pub fn page_count(&self) -> usize {
        let len = self.filtered_rows().len();
        len.div_ceil(COMPARE_PAGE_SIZE).max(1)
    }

    pub fn visible_rows(&self) -> Vec<usize> {
        let filtered = self.filtered_rows();
        let page = self.page.min(self.page_count().saturating_sub(1));
        filtered
            .iter()
            .skip(page.saturating_mul(COMPARE_PAGE_SIZE))
            .take(COMPARE_PAGE_SIZE)
            .copied()
            .collect()
    }

    pub fn selected(&self) -> Option<&CompareRowView> {
        self.result.as_ref()?.rows.get(self.selected_row?)
    }

    pub fn is_scanning(&self) -> bool {
        self.phase == ComparePhase::Scanning
    }

    pub fn is_planning(&self) -> bool {
        self.phase == ComparePhase::Planning
    }

    pub fn is_merging(&self) -> bool {
        self.phase.is_merge_busy()
    }

    fn visible_conflicts(plan: &ComparePlanView) -> usize {
        plan.conflicts
            .iter()
            .filter(|conflict| conflict.kind != ComparePlanConflictKind::Identical)
            .count()
    }

    pub fn plan_detail_len(&self) -> usize {
        self.plan.as_ref().map_or(0, |plan| {
            plan.renamed
                .len()
                .saturating_add(Self::visible_conflicts(plan))
        })
    }

    pub fn plan_detail_page_count(&self) -> usize {
        self.plan_detail_len()
            .div_ceil(COMPARE_PLAN_PAGE_SIZE)
            .max(1)
    }

    fn next_token(&mut self) -> u64 {
        self.token_seq = self.token_seq.saturating_add(1);
        self.token_seq
    }

    fn active_token(&self) -> Option<u64> {
        match self.phase {
            ComparePhase::Scanning => Some(self.scan_token),
            ComparePhase::Planning => Some(self.plan_token),
            ComparePhase::Merging | ComparePhase::MergeCancelling => Some(self.merge_token),
            _ => None,
        }
    }
}

fn path_contains(parent: &VfsPath, child: &VfsPath) -> bool {
    let parent = parent.as_canonical_string().to_lowercase();
    let child = child.as_canonical_string().to_lowercase();
    child == parent
        || (child.starts_with(&parent)
            && (parent.ends_with('/') || child.as_bytes().get(parent.len()) == Some(&b'/')))
}

fn validate_roots(source: &VfsPath, target: &VfsPath) -> Result<(), CompareBlockReason> {
    if source.scheme() != VfsScheme::Local || target.scheme() != VfsScheme::Local {
        return Err(CompareBlockReason::NotLocal);
    }
    if source
        .as_canonical_string()
        .eq_ignore_ascii_case(&target.as_canonical_string())
    {
        return Err(CompareBlockReason::Same);
    }
    if path_contains(source, target) || path_contains(target, source) {
        return Err(CompareBlockReason::Nested);
    }
    Ok(())
}

fn suggest_output(source: &VfsPath, target: &VfsPath) -> String {
    let parent = source.parent().unwrap_or_else(|| source.clone());
    let left = source.file_name().trim();
    let right = target.file_name().trim();
    let name = if left.is_empty() && right.is_empty() {
        "合并输出".to_owned()
    } else if left.is_empty() {
        format!("{right} 合并")
    } else if right.is_empty() || left.eq_ignore_ascii_case(right) {
        format!("{left} 合并")
    } else {
        format!("{left} + {right} 合并")
    };
    parent.join(&name).as_canonical_string()
}

impl AppState {
    pub fn compare(&self) -> Option<&CompareUiState> {
        self.compare.as_ref()
    }

    pub fn compare_open(&self) -> bool {
        self.compare.is_some()
    }

    pub(crate) fn dispatch_compare_action(&mut self, action: Action) -> Vec<Effect> {
        let Action::Compare(action) = action else {
            return Vec::new();
        };
        let mut effects = Vec::new();
        match action {
            CompareAction::Open => {
                if self.compare.is_some() {
                    return effects;
                }
                self.clear_transient_overlays();
                self.pending_delete = None;
                self.history = None;
                if self.dialog_assistant.open {
                    let mut closed =
                        self.dispatch(Action::Assistant(super::AssistantAction::Close));
                    effects.append(&mut closed);
                }
                let source = self.left.active().map(|tab| tab.path.clone());
                let target = self.right.active().map(|tab| tab.path.clone());
                let Some(source) = source else {
                    return effects;
                };
                let Some(target) = target else {
                    return effects;
                };
                let block_reason = if !self.dual_pane {
                    Some(CompareBlockReason::SinglePane)
                } else {
                    validate_roots(&source, &target).err()
                };
                let output = suggest_output(&source, &target);
                let phase = if block_reason.is_some() {
                    ComparePhase::Blocked
                } else {
                    ComparePhase::Ready
                };
                self.compare = Some(CompareUiState {
                    phase,
                    source_pane: PaneId::Left,
                    source_root: source.as_canonical_string(),
                    target_root: target.as_canonical_string(),
                    block_reason,
                    error: None,
                    notice: None,
                    scan_token: 0,
                    plan_token: 0,
                    merge_token: 0,
                    result: None,
                    progress: CompareProgressView::default(),
                    merge_bytes: 0,
                    plan: None,
                    filter_unmatched: false,
                    category: None,
                    selected_row: None,
                    page: 0,
                    plan_page: 0,
                    output_path: output,
                    token_seq: 0,
                });
                self.focus = FocusTarget::ModalDialog;
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::Close | CompareAction::Escape => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                let mut seen = Vec::new();
                for token in [ui.scan_token, ui.plan_token, ui.merge_token] {
                    if token != 0 && !seen.contains(&token) {
                        seen.push(token);
                        effects.push(Effect::Compare(CompareEffect::Cancel { token }));
                    }
                }
                if matches!(ui.phase, ComparePhase::Planning | ComparePhase::Scanning) {
                    ui.token_seq = ui.token_seq.saturating_add(1);
                }
                self.compare = None;
                self.focus = FocusTarget::FileList(self.active_pane);
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::Swap => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if let Some(token) = ui.active_token() {
                    effects.push(Effect::Compare(CompareEffect::Cancel { token }));
                }
                if ui.plan_token != 0 && ui.active_token() != Some(ui.plan_token) {
                    effects.push(Effect::Compare(CompareEffect::Cancel {
                        token: ui.plan_token,
                    }));
                }
                ui.source_pane = ui.source_pane.other();
                std::mem::swap(&mut ui.source_root, &mut ui.target_root);
                ui.phase = if ui.block_reason.is_some() {
                    ComparePhase::Blocked
                } else {
                    ComparePhase::Ready
                };
                ui.error = None;
                ui.notice = None;
                ui.result = None;
                ui.plan = None;
                ui.progress = CompareProgressView::default();
                ui.merge_bytes = 0;
                ui.filter_unmatched = false;
                ui.category = None;
                ui.selected_row = None;
                ui.page = 0;
                ui.plan_page = 0;
                let token = ui.next_token();
                if ui.plan_token != 0 && token != ui.plan_token {
                    effects.push(Effect::Compare(CompareEffect::Cancel {
                        token: ui.plan_token,
                    }));
                }
                ui.scan_token = token;
                ui.plan_token = token;
                ui.merge_token = token;
                let (source, target) = (
                    VfsPath::from_raw(&ui.source_root),
                    VfsPath::from_raw(&ui.target_root),
                );
                ui.output_path = suggest_output(&source, &target);
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::StartScan => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if ui.phase == ComparePhase::Blocked || ui.phase.is_busy() {
                    return effects;
                }
                let token = ui.next_token();
                if ui.plan_token != 0 && ui.plan_token != token {
                    effects.push(Effect::Compare(CompareEffect::Cancel {
                        token: ui.plan_token,
                    }));
                }
                ui.scan_token = token;
                ui.plan_token = token;
                ui.merge_token = token;
                ui.phase = ComparePhase::Scanning;
                ui.error = None;
                ui.notice = None;
                ui.result = None;
                ui.plan = None;
                ui.progress = CompareProgressView {
                    stage: Some(CompareProgressStage::Source),
                    entries: 0,
                };
                ui.merge_bytes = 0;
                ui.selected_row = None;
                ui.page = 0;
                ui.plan_page = 0;
                effects.push(Effect::Compare(CompareEffect::Scan {
                    token,
                    source_root: ui.source_root.clone(),
                    target_root: ui.target_root.clone(),
                }));
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::CancelScan => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if ui.phase != ComparePhase::Scanning {
                    return effects;
                }
                let old = ui.scan_token;
                let token = ui.next_token();
                ui.scan_token = token;
                ui.phase = ComparePhase::ScanCancelled;
                ui.progress = CompareProgressView::default();
                effects.push(Effect::Compare(CompareEffect::Cancel { token: old }));
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::Progress {
                token,
                stage,
                entries,
            } => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                match ui.phase {
                    ComparePhase::Scanning
                        if token == ui.scan_token
                            && matches!(
                                stage,
                                CompareProgressStage::Source | CompareProgressStage::Target
                            ) =>
                    {
                        ui.progress = CompareProgressView {
                            stage: Some(stage),
                            entries,
                        };
                    }
                    ComparePhase::Planning
                        if token == ui.plan_token && stage == CompareProgressStage::Plan =>
                    {
                        ui.progress = CompareProgressView {
                            stage: Some(stage),
                            entries,
                        };
                    }
                    _ => {}
                }
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::ScanReady { token, result } => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if ui.phase != ComparePhase::Scanning || token != ui.scan_token {
                    return effects;
                }
                ui.result = Some(result);
                ui.phase = ComparePhase::Result;
                ui.error = None;
                ui.notice = None;
                ui.selected_row = None;
                ui.page = 0;
                ui.plan_page = 0;
                ui.progress = CompareProgressView::default();
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::ScanFailed { token, message } => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if ui.phase != ComparePhase::Scanning || token != ui.scan_token {
                    return effects;
                }
                ui.result = None;
                ui.plan = None;
                ui.phase = ComparePhase::ScanFailed;
                ui.error = Some(message);
                ui.progress = CompareProgressView::default();
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::ScanCancelled { token } => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if ui.phase == ComparePhase::Scanning && token == ui.scan_token {
                    ui.phase = ComparePhase::ScanCancelled;
                    ui.progress = CompareProgressView::default();
                    effects.push(Effect::InvalidateUi);
                }
            }
            CompareAction::SetFilterUnmatched(value) => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                ui.filter_unmatched = value;
                ui.page = 0;
                ui.selected_row = None;
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::ToggleFilterUnmatched => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                ui.filter_unmatched = !ui.filter_unmatched;
                ui.page = 0;
                ui.selected_row = None;
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::SelectCategory(category) => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                ui.category = category;
                ui.page = 0;
                ui.selected_row = None;
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::SelectRow(row) => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                let valid = ui
                    .result
                    .as_ref()
                    .is_some_and(|result| row < result.rows.len());
                if valid {
                    ui.selected_row = Some(row);
                    effects.push(Effect::InvalidateUi);
                }
            }
            CompareAction::Page(delta) => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                let max = ui.page_count().saturating_sub(1);
                let next = if delta < 0 {
                    ui.page.saturating_sub(delta.unsigned_abs() as usize)
                } else {
                    ui.page.saturating_add(delta as usize)
                };
                ui.page = next.min(max);
                ui.selected_row = None;
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::PlanPage(delta) => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if ui.plan.is_none() {
                    return effects;
                }
                let max = ui.plan_detail_page_count().saturating_sub(1);
                let next = if delta < 0 {
                    ui.plan_page.saturating_sub(delta.unsigned_abs() as usize)
                } else {
                    ui.plan_page.saturating_add(delta as usize)
                };
                ui.plan_page = next.min(max);
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::SetOutput(text) => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if ui.phase.is_merge_busy() {
                    return effects;
                }
                let cleaned: String = text
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .take(4096)
                    .collect();
                if cleaned == ui.output_path {
                    return effects;
                }
                ui.output_path = cleaned;
                if matches!(
                    ui.phase,
                    ComparePhase::Planning
                        | ComparePhase::PlanReady
                        | ComparePhase::PlanFailed
                        | ComparePhase::PlanCancelled
                        | ComparePhase::Merged
                        | ComparePhase::MergeFailed
                        | ComparePhase::MergeCancelled
                ) {
                    effects.push(Effect::Compare(CompareEffect::Cancel {
                        token: ui.plan_token,
                    }));
                }
                if matches!(
                    ui.phase,
                    ComparePhase::Planning
                        | ComparePhase::PlanReady
                        | ComparePhase::PlanFailed
                        | ComparePhase::PlanCancelled
                        | ComparePhase::Merged
                        | ComparePhase::MergeFailed
                        | ComparePhase::MergeCancelled
                ) {
                    let token = ui.next_token();
                    ui.plan_token = token;
                    ui.phase = if ui.result.is_some() {
                        ComparePhase::Result
                    } else {
                        ComparePhase::Ready
                    };
                    ui.plan = None;
                    ui.plan_page = 0;
                    ui.error = None;
                    ui.notice = None;
                    ui.progress = CompareProgressView::default();
                }
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::StartPlan => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                let Some(result) = ui.result.as_ref() else {
                    return effects;
                };
                if ui.phase.is_busy()
                    || matches!(ui.phase, ComparePhase::Blocked | ComparePhase::Scanning)
                    || result.counts.total == 0
                {
                    return effects;
                }
                if ui.output_path.trim().is_empty() {
                    ui.phase = ComparePhase::PlanFailed;
                    ui.error = Some("Choose a brand-new output folder first.".into());
                    ui.plan = None;
                    effects.push(Effect::InvalidateUi);
                    return effects;
                }
                let token = ui.next_token();
                if ui.plan_token != 0 && token != ui.plan_token {
                    effects.push(Effect::Compare(CompareEffect::Cancel {
                        token: ui.plan_token,
                    }));
                }
                ui.plan_token = token;
                ui.merge_token = token;
                ui.phase = ComparePhase::Planning;
                ui.plan = None;
                ui.plan_page = 0;
                ui.error = None;
                ui.notice = None;
                ui.progress = CompareProgressView {
                    stage: Some(CompareProgressStage::Plan),
                    entries: 0,
                };
                ui.merge_bytes = 0;
                effects.push(Effect::Compare(CompareEffect::Plan {
                    token,
                    target: ui.output_path.trim().to_owned(),
                    roots: vec![ui.source_root.clone(), ui.target_root.clone()],
                }));
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::CancelPlan => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if ui.phase != ComparePhase::Planning {
                    return effects;
                }
                let old = ui.plan_token;
                let token = ui.next_token();
                ui.plan_token = token;
                ui.phase = ComparePhase::PlanCancelled;
                ui.progress = CompareProgressView::default();
                effects.push(Effect::Compare(CompareEffect::Cancel { token: old }));
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::PlanReady { token, plan } => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if ui.phase != ComparePhase::Planning || token != ui.plan_token {
                    return effects;
                }
                ui.plan = Some(plan);
                ui.phase = ComparePhase::PlanReady;
                ui.plan_page = 0;
                ui.error = None;
                ui.notice = None;
                ui.progress = CompareProgressView::default();
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::PlanFailed { token, message } => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if ui.phase != ComparePhase::Planning || token != ui.plan_token {
                    return effects;
                }
                ui.plan = None;
                ui.phase = ComparePhase::PlanFailed;
                ui.error = Some(message);
                ui.progress = CompareProgressView::default();
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::PlanCancelled { token } => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if ui.phase == ComparePhase::Planning && token == ui.plan_token {
                    ui.plan = None;
                    ui.phase = ComparePhase::PlanCancelled;
                    ui.progress = CompareProgressView::default();
                    effects.push(Effect::InvalidateUi);
                }
            }
            CompareAction::ConfirmMerge => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if ui.phase != ComparePhase::PlanReady || ui.plan.is_none() {
                    return effects;
                }
                let token = ui.next_token();
                let plan_token = ui.plan_token;
                ui.merge_token = token;
                ui.phase = ComparePhase::Merging;
                ui.merge_bytes = 0;
                ui.error = None;
                ui.notice = None;
                effects.push(Effect::Compare(CompareEffect::Merge { token, plan_token }));
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::CancelMerge => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if ui.phase != ComparePhase::Merging {
                    return effects;
                }
                let token = ui.merge_token;
                ui.phase = ComparePhase::MergeCancelling;
                ui.notice = Some("Cancellation requested; waiting for the worker to stop.".into());
                effects.push(Effect::Compare(CompareEffect::Cancel { token }));
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::MergeProgress { token, bytes } => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if token == ui.merge_token && ui.phase.is_merge_busy() {
                    ui.merge_bytes = bytes;
                    effects.push(Effect::InvalidateUi);
                }
            }
            CompareAction::MergeSucceeded { token, bytes } => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if token != ui.merge_token || !ui.phase.is_merge_busy() {
                    return effects;
                }
                ui.phase = ComparePhase::Merged;
                ui.merge_bytes = bytes;
                ui.error = None;
                ui.notice = None;
                effects.push(Effect::InvalidateUi);
            }
            CompareAction::MergeCancelled { token } => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if token == ui.merge_token && ui.phase.is_merge_busy() {
                    ui.phase = ComparePhase::MergeCancelled;
                    ui.error = None;
                    ui.notice = Some(
                        "Merge was cancelled before verification; no output was published.".into(),
                    );
                    effects.push(Effect::InvalidateUi);
                }
            }
            CompareAction::MergeFailed { token, message } => {
                let Some(ui) = self.compare.as_mut() else {
                    return effects;
                };
                if token == ui.merge_token && ui.phase.is_merge_busy() {
                    ui.phase = ComparePhase::MergeFailed;
                    ui.error = Some(message);
                    ui.notice = None;
                    effects.push(Effect::InvalidateUi);
                }
            }
            CompareAction::Locate(side) => {
                let Some(ui) = self.compare.as_ref() else {
                    return effects;
                };
                if ui.phase.is_busy() {
                    return effects;
                }
                let Some(row) = ui.selected() else {
                    return effects;
                };
                let (pane, root, rel) = match side {
                    CompareSide::Source => (
                        ui.source_pane,
                        ui.source_root.clone(),
                        Some(row.path.clone()),
                    ),
                    CompareSide::Target => (
                        ui.source_pane.other(),
                        ui.target_root.clone(),
                        row.target.clone(),
                    ),
                };
                let Some(rel) = rel else {
                    return effects;
                };
                let full = VfsPath::from_raw(&format!(
                    "{}/{}",
                    root.trim_end_matches('/'),
                    rel.trim_start_matches('/')
                ));
                let Some(parent) = full.parent() else {
                    return effects;
                };
                let stale_plan_token = ui.plan_token;
                self.compare = None;
                if stale_plan_token != 0 {
                    effects.push(Effect::Compare(CompareEffect::Cancel {
                        token: stale_plan_token,
                    }));
                }
                self.focus = FocusTarget::FileList(pane);
                let mut navigate = self.dispatch(Action::Navigate { pane, path: parent });
                effects.append(&mut navigate);
                effects.push(Effect::InvalidateUi);
            }
        }
        effects
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppState;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn row(path: &str, category: CompareCategory, target: Option<&str>) -> CompareRowView {
        CompareRowView {
            path: path.to_owned(),
            category,
            target: target.map(str::to_owned),
            other_matches: Vec::new(),
            other_match_count: 0,
            unknown: matches!(category, CompareCategory::Unknown)
                .then_some(CompareUnknown::SameIdentity),
            same_identity: matches!(category, CompareCategory::Unknown),
        }
    }

    fn result_for(rows: Vec<CompareRowView>) -> CompareResultView {
        let mut counts = CompareCounts::default();
        for row in &rows {
            counts.total += 1;
            match row.category {
                CompareCategory::Same => counts.same += 1,
                CompareCategory::Relocated => counts.relocated += 1,
                CompareCategory::Different => counts.different += 1,
                CompareCategory::Missing => counts.missing += 1,
                CompareCategory::Unknown => counts.unknown += 1,
            }
        }
        CompareResultView {
            rows,
            counts,
            shared_targets: Vec::new(),
        }
    }

    fn state_with(left: &str, right: &str) -> AppState {
        let (state, _) = AppState::new(VfsPath::from_raw(left), VfsPath::from_raw(right), None);
        state
    }

    fn scan_effect(
        effects: &[Effect],
    ) -> Result<(u64, String, String), Box<dyn std::error::Error>> {
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Compare(CompareEffect::Scan {
                    token,
                    source_root,
                    target_root,
                }) => Some((*token, source_root.clone(), target_root.clone())),
                _ => None,
            })
            .ok_or_else(|| std::io::Error::other("missing scan effect").into())
    }

    fn ready_state(rows: Vec<CompareRowView>) -> Result<AppState, Box<dyn std::error::Error>> {
        let mut state = state_with("C:/Left", "C:/Right");
        state.dispatch(Action::Compare(CompareAction::Open));
        let effects = state.dispatch(Action::Compare(CompareAction::StartScan));
        let (token, _, _) = scan_effect(&effects)?;
        state.dispatch(Action::Compare(CompareAction::ScanReady {
            token,
            result: result_for(rows),
        }));
        Ok(state)
    }

    #[test]
    fn open_initial_direction_swap_and_invalid_roots() -> TestResult {
        let mut state = state_with("C:/Left", "C:/Right");
        let effects = state.dispatch(Action::Compare(CompareAction::Open));
        assert!(effects.contains(&Effect::InvalidateUi));
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.phase, ComparePhase::Ready);
        assert_eq!(ui.source_pane, PaneId::Left);
        assert_eq!(ui.source_root, "C:/Left");
        assert_eq!(ui.target_root, "C:/Right");
        assert!(ui.output_path.contains("Left + Right"));
        assert!(ui.result.is_none());
        assert_eq!(state.focus, FocusTarget::ModalDialog);

        let effects = state.dispatch(Action::Compare(CompareAction::Swap));
        assert!(!effects
            .iter()
            .any(|effect| matches!(effect, Effect::Compare(CompareEffect::Scan { .. }))));
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.source_pane, PaneId::Right);
        assert_eq!(ui.source_root, "C:/Right");
        assert_eq!(ui.target_root, "C:/Left");
        assert_eq!(ui.phase, ComparePhase::Ready);
        assert!(ui.output_path.contains("Right + Left"));

        let mut same = state_with("C:/Same", "C:/Same");
        same.dispatch(Action::Compare(CompareAction::Open));
        let ui = same
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.phase, ComparePhase::Blocked);
        assert_eq!(ui.block_reason, Some(CompareBlockReason::Same));
        assert!(same
            .dispatch(Action::Compare(CompareAction::StartScan))
            .iter()
            .all(|effect| !matches!(effect, Effect::Compare(CompareEffect::Scan { .. }))));

        let mut nested = state_with("C:/Left", "C:/Left/sub");
        nested.dispatch(Action::Compare(CompareAction::Open));
        assert_eq!(
            nested.compare().and_then(|ui| ui.block_reason),
            Some(CompareBlockReason::Nested)
        );

        let mut virtual_root =
            AppState::new(VfsPath::from_raw("C:/Left"), VfsPath::volumes_root(), None).0;
        virtual_root.dispatch(Action::Compare(CompareAction::Open));
        assert_eq!(
            virtual_root.compare().and_then(|ui| ui.block_reason),
            Some(CompareBlockReason::NotLocal)
        );

        let mut single = state_with("C:/Left", "C:/Right");
        single.dispatch(Action::ToggleDualPane);
        single.dispatch(Action::Compare(CompareAction::Open));
        assert_eq!(
            single.compare().and_then(|ui| ui.block_reason),
            Some(CompareBlockReason::SinglePane)
        );
        Ok(())
    }

    #[test]
    fn scan_lifecycle_rejects_stale_results_and_cancel() -> TestResult {
        let mut state = state_with("C:/Left", "C:/Right");
        state.dispatch(Action::Compare(CompareAction::Open));
        let effects = state.dispatch(Action::Compare(CompareAction::StartScan));
        let (token, source_root, target_root) = scan_effect(&effects)?;
        assert_eq!(source_root, "C:/Left");
        assert_eq!(target_root, "C:/Right");
        assert_eq!(
            state.compare().map(|ui| ui.phase),
            Some(ComparePhase::Scanning)
        );
        state.dispatch(Action::Compare(CompareAction::Progress {
            token: token.saturating_add(100),
            stage: CompareProgressStage::Source,
            entries: 99,
        }));
        assert_eq!(state.compare().map(|ui| ui.progress.entries), Some(0));
        state.dispatch(Action::Compare(CompareAction::Progress {
            token,
            stage: CompareProgressStage::Source,
            entries: 7,
        }));
        assert_eq!(state.compare().map(|ui| ui.progress.entries), Some(7));

        let sample = result_for(vec![row("/a", CompareCategory::Missing, None)]);
        state.dispatch(Action::Compare(CompareAction::ScanReady {
            token: token.saturating_add(100),
            result: sample.clone(),
        }));
        assert!(state.compare().and_then(|ui| ui.result.as_ref()).is_none());
        state.dispatch(Action::Compare(CompareAction::ScanReady {
            token,
            result: sample,
        }));
        assert_eq!(
            state.compare().map(|ui| ui.phase),
            Some(ComparePhase::Result)
        );

        // A newer scan invalidates replies from the previous generation.
        let effects = state.dispatch(Action::Compare(CompareAction::StartScan));
        let (second, _, _) = scan_effect(&effects)?;
        assert!(second > token);
        state.dispatch(Action::Compare(CompareAction::ScanReady {
            token,
            result: result_for(vec![]),
        }));
        assert!(state.compare().and_then(|ui| ui.result.as_ref()).is_none());
        state.dispatch(Action::Compare(CompareAction::ScanFailed {
            token: second,
            message: "unreadable source".into(),
        }));
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.phase, ComparePhase::ScanFailed);
        assert!(
            ui.result.is_none(),
            "a failure must not look like zero rows"
        );
        assert_eq!(ui.error.as_deref(), Some("unreadable source"));

        let effects = state.dispatch(Action::Compare(CompareAction::StartScan));
        let (third, _, _) = scan_effect(&effects)?;
        let effects = state.dispatch(Action::Compare(CompareAction::CancelScan));
        assert!(effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Compare(CompareEffect::Cancel { token }) if *token == third
            )
        }));
        assert_eq!(
            state.compare().map(|ui| ui.phase),
            Some(ComparePhase::ScanCancelled)
        );
        state.dispatch(Action::Compare(CompareAction::ScanReady {
            token: third,
            result: result_for(vec![]),
        }));
        assert!(state.compare().and_then(|ui| ui.result.as_ref()).is_none());

        // Closing a running scan cancels it; a late reply is harmless.
        let effects = state.dispatch(Action::Compare(CompareAction::StartScan));
        let (fourth, _, _) = scan_effect(&effects)?;
        let effects = state.dispatch(Action::Compare(CompareAction::Close));
        assert!(effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Compare(CompareEffect::Cancel { token }) if *token == fourth
            )
        }));
        assert!(!state.compare_open());
        let effects = state.dispatch(Action::Compare(CompareAction::ScanReady {
            token: fourth,
            result: result_for(vec![]),
        }));
        assert!(effects.is_empty());
        assert!(!state.compare_open());
        Ok(())
    }

    #[test]
    fn filters_categories_and_paging_use_snapshot_counts() -> TestResult {
        let mut rows = Vec::new();
        for index in 0..30usize {
            rows.push(row(
                &format!("/same{index}"),
                CompareCategory::Same,
                Some(&format!("/same{index}")),
            ));
        }
        rows.push(row(
            "/moved",
            CompareCategory::Relocated,
            Some("/moved-new"),
        ));
        rows.push(row(
            "/different",
            CompareCategory::Different,
            Some("/different"),
        ));
        rows.push(row("/missing", CompareCategory::Missing, None));
        rows.push(row("/unknown", CompareCategory::Unknown, Some("/unknown")));
        let mut state = ready_state(rows)?;
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.filtered_rows().len(), 34);
        assert_eq!(&ui.visible_rows()[..4], &[31, 32, 33, 0]);
        assert_eq!(ui.page_count(), 5);
        assert_eq!(ui.visible_rows().len(), COMPARE_PAGE_SIZE);
        assert_eq!(
            ui.result.as_ref().map(|result| result.counts.matched()),
            Some(31)
        );
        assert_eq!(
            ui.result.as_ref().map(|result| result.counts.total),
            Some(34)
        );

        state.dispatch(Action::Compare(CompareAction::SetFilterUnmatched(true)));
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.filtered_rows().len(), 3);
        assert_eq!(ui.page_count(), 1);
        state.dispatch(Action::Compare(CompareAction::SelectCategory(Some(
            CompareCategory::Missing,
        ))));
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.filtered_rows().len(), 1);
        assert_eq!(
            ui.result
                .as_ref()
                .and_then(|result| result.rows.get(ui.filtered_rows()[0]))
                .map(|row| row.path.as_str()),
            Some("/missing")
        );

        state.dispatch(Action::Compare(CompareAction::SetFilterUnmatched(false)));
        state.dispatch(Action::Compare(CompareAction::SelectCategory(Some(
            CompareCategory::Same,
        ))));
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.filtered_rows().len(), 30);
        assert_eq!(ui.page_count(), 4);
        state.dispatch(Action::Compare(CompareAction::Page(99)));
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.page, 3);
        assert_eq!(ui.visible_rows().len(), 6);
        state.dispatch(Action::Compare(CompareAction::Page(-99)));
        assert_eq!(state.compare().map(|ui| ui.page), Some(0));
        state.dispatch(Action::Compare(CompareAction::SelectCategory(None)));
        state.dispatch(Action::Compare(CompareAction::SelectRow(31)));
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(
            ui.selected().map(|row| row.path.as_str()),
            Some("/different")
        );
        state.dispatch(Action::Compare(CompareAction::SelectRow(9999)));
        assert_eq!(state.compare().and_then(|ui| ui.selected_row), Some(31));
        Ok(())
    }

    fn sample_plan() -> ComparePlanView {
        ComparePlanView {
            target: "C:/Left + Right 合并".into(),
            bytes: 1400 * 19,
            free_bytes: 1_000_000,
            file_count: 1400,
            dir_count: 6,
            output_count: 1406,
            duplicate_outputs: 600,
            conflicts: vec![ComparePlanConflictView {
                kind: ComparePlanConflictKind::Different,
                source: "/conflict/c0.bin".into(),
                output: "/conflict/c0 (2).bin".into(),
            }],
            renamed: vec![ComparePlanRenameView {
                source_root: "C:/Right".into(),
                source: "/orig/o0.bin".into(),
                output: "/moved/o0.bin".into(),
            }],
        }
    }

    fn plan_effect(
        effects: &[Effect],
    ) -> Result<(u64, String, Vec<String>), Box<dyn std::error::Error>> {
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Compare(CompareEffect::Plan {
                    token,
                    target,
                    roots,
                }) => Some((*token, target.clone(), roots.clone())),
                _ => None,
            })
            .ok_or_else(|| std::io::Error::other("missing plan effect").into())
    }

    fn merge_effect(effects: &[Effect]) -> Option<(u64, u64)> {
        effects.iter().find_map(|effect| match effect {
            Effect::Compare(CompareEffect::Merge { token, plan_token }) => {
                Some((*token, *plan_token))
            }
            _ => None,
        })
    }

    #[test]
    fn plan_review_and_merge_flow_requires_the_reviewed_plan() -> TestResult {
        let mut state = ready_state(vec![
            row("/a", CompareCategory::Same, Some("/a")),
            row("/b", CompareCategory::Missing, None),
        ])?;
        // Cannot confirm before a plan preview exists.
        assert!(
            merge_effect(&state.dispatch(Action::Compare(CompareAction::ConfirmMerge))).is_none()
        );
        let effects = state.dispatch(Action::Compare(CompareAction::StartPlan));
        let (plan_request, target, roots) = plan_effect(&effects)?;
        assert_eq!(
            target,
            state
                .compare()
                .map(|ui| ui.output_path.clone())
                .unwrap_or_default()
                .trim()
        );
        assert_eq!(roots, vec!["C:/Left".to_string(), "C:/Right".to_string()]);
        assert_eq!(
            state.compare().map(|ui| ui.phase),
            Some(ComparePhase::Planning)
        );
        state.dispatch(Action::Compare(CompareAction::Progress {
            token: plan_request.saturating_add(50),
            stage: CompareProgressStage::Plan,
            entries: 1000,
        }));
        assert_eq!(state.compare().map(|ui| ui.progress.entries), Some(0));
        state.dispatch(Action::Compare(CompareAction::Progress {
            token: plan_request,
            stage: CompareProgressStage::Plan,
            entries: 1000,
        }));
        assert_eq!(state.compare().map(|ui| ui.progress.entries), Some(1000));
        state.dispatch(Action::Compare(CompareAction::PlanReady {
            token: plan_request.saturating_add(50),
            plan: sample_plan(),
        }));
        assert!(state.compare().and_then(|ui| ui.plan.as_ref()).is_none());
        state.dispatch(Action::Compare(CompareAction::PlanReady {
            token: plan_request,
            plan: sample_plan(),
        }));
        assert_eq!(
            state.compare().map(|ui| ui.phase),
            Some(ComparePhase::PlanReady)
        );

        let effects = state.dispatch(Action::Compare(CompareAction::ConfirmMerge));
        let (merge_token, plan_token) =
            merge_effect(&effects).ok_or_else(|| std::io::Error::other("no merge effect"))?;
        assert_eq!(plan_token, plan_request);
        assert_eq!(
            state.compare().map(|ui| ui.phase),
            Some(ComparePhase::Merging)
        );
        state.dispatch(Action::Compare(CompareAction::MergeProgress {
            token: merge_token,
            bytes: 42,
        }));
        assert_eq!(state.compare().map(|ui| ui.merge_bytes), Some(42));
        state.dispatch(Action::Compare(CompareAction::MergeFailed {
            token: merge_token,
            message: "source changed; preview again".into(),
        }));
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.phase, ComparePhase::MergeFailed);
        assert_eq!(ui.error.as_deref(), Some("source changed; preview again"));
        assert!(
            merge_effect(&state.dispatch(Action::Compare(CompareAction::ConfirmMerge))).is_none()
        );

        // A new plan is required after a failure, and cancelling only affects its own token.
        let effects = state.dispatch(Action::Compare(CompareAction::StartPlan));
        let (second_plan, _, _) = plan_effect(&effects)?;
        state.dispatch(Action::Compare(CompareAction::PlanReady {
            token: second_plan,
            plan: sample_plan(),
        }));
        let effects = state.dispatch(Action::Compare(CompareAction::ConfirmMerge));
        let (second_merge, _) =
            merge_effect(&effects).ok_or_else(|| std::io::Error::other("no merge effect"))?;
        let effects = state.dispatch(Action::Compare(CompareAction::CancelMerge));
        assert!(effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Compare(CompareEffect::Cancel { token }) if *token == second_merge
            )
        }));
        assert_eq!(
            state.compare().map(|ui| ui.phase),
            Some(ComparePhase::MergeCancelling)
        );
        state.dispatch(Action::Compare(CompareAction::MergeSucceeded {
            token: second_merge.saturating_add(1),
            bytes: 1,
        }));
        assert_eq!(
            state.compare().map(|ui| ui.phase),
            Some(ComparePhase::MergeCancelling)
        );
        state.dispatch(Action::Compare(CompareAction::MergeCancelled {
            token: second_merge,
        }));
        assert_eq!(
            state.compare().map(|ui| ui.phase),
            Some(ComparePhase::MergeCancelled)
        );

        let effects = state.dispatch(Action::Compare(CompareAction::StartPlan));
        let (third_plan, _, _) = plan_effect(&effects)?;
        state.dispatch(Action::Compare(CompareAction::PlanReady {
            token: third_plan,
            plan: sample_plan(),
        }));
        let effects = state.dispatch(Action::Compare(CompareAction::ConfirmMerge));
        let (third_merge, _) =
            merge_effect(&effects).ok_or_else(|| std::io::Error::other("no merge effect"))?;
        state.dispatch(Action::Compare(CompareAction::MergeSucceeded {
            token: third_merge,
            bytes: 1400 * 19,
        }));
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.phase, ComparePhase::Merged);
        assert_eq!(ui.merge_bytes, 1400 * 19);
        assert_eq!(ui.plan.as_ref().map(|plan| plan.file_count), Some(1400));

        // Editing the output path after review invalidates that plan generation.
        let effects = state.dispatch(Action::Compare(CompareAction::SetOutput(
            "C:/other-output".into(),
        )));
        assert!(plan_effect(&effects).is_err());
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.phase, ComparePhase::Result);
        assert!(ui.plan.is_none());
        state.dispatch(Action::Compare(CompareAction::PlanReady {
            token: third_plan,
            plan: sample_plan(),
        }));
        assert!(state.compare().and_then(|ui| ui.plan.as_ref()).is_none());
        Ok(())
    }

    #[test]
    fn swap_cancels_an_in_flight_scan_and_clears_results() -> TestResult {
        let mut state = ready_state(vec![row("/a", CompareCategory::Missing, None)])?;
        let effects = state.dispatch(Action::Compare(CompareAction::StartScan));
        let (token, _, _) = scan_effect(&effects)?;
        let effects = state.dispatch(Action::Compare(CompareAction::Swap));
        assert!(effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Compare(CompareEffect::Cancel { token: old }) if *old == token
            )
        }));
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.phase, ComparePhase::Ready);
        assert!(ui.result.is_none());
        state.dispatch(Action::Compare(CompareAction::ScanReady {
            token,
            result: result_for(vec![row("/stale", CompareCategory::Missing, None)]),
        }));
        assert!(state.compare().and_then(|ui| ui.result.as_ref()).is_none());
        Ok(())
    }

    #[test]
    fn plan_detail_pages_cover_conflicts_and_renames() -> TestResult {
        let mut state = ready_state(vec![row("/a", CompareCategory::Missing, None)])?;
        let effects = state.dispatch(Action::Compare(CompareAction::StartPlan));
        let (token, _, _) = plan_effect(&effects)?;
        let mut plan = sample_plan();
        for index in 0..8 {
            plan.renamed.push(ComparePlanRenameView {
                source_root: "C:/Right".into(),
                source: format!("/rename{index}"),
                output: format!("/renamed{index}"),
            });
        }
        state.dispatch(Action::Compare(CompareAction::PlanReady { token, plan }));
        let ui = state
            .compare()
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        assert_eq!(ui.plan_detail_len(), 10);
        assert_eq!(ui.plan_detail_page_count(), 3);
        assert_eq!(ui.plan_page, 0);
        state.dispatch(Action::Compare(CompareAction::PlanPage(1)));
        assert_eq!(state.compare().map(|ui| ui.plan_page), Some(1));
        state.dispatch(Action::Compare(CompareAction::PlanPage(99)));
        assert_eq!(state.compare().map(|ui| ui.plan_page), Some(2));
        state.dispatch(Action::Compare(CompareAction::PlanPage(-99)));
        assert_eq!(state.compare().map(|ui| ui.plan_page), Some(0));
        Ok(())
    }
}
