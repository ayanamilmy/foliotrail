//! Deterministic geometry for the File History sheet (timeline, branch tree, compare, dialogs).
//! Shared identically by Direct2D painting and Win32 hit-testing.

use std::collections::{BTreeMap, HashMap};

use core_state::{
    HistoryBranchKind, HistoryBusy, HistoryCompareSide, HistoryMergeChoice, HistoryMode,
    HistoryNoteKind, HistoryNoteView, HistoryOverview, HistoryUiState,
};

use crate::layout::{HitTarget, RectF, WindowLayout};
use core_state::ViewModel;

pub const HISTORY_HEADER_H: f32 = 112.0;
pub const HISTORY_FOOTER_H: f32 = 30.0;
pub const TIMELINE_ROW_H: f32 = 82.0;
pub const GRAPH_NODE_H: f32 = 48.0;
pub const PREVIEW_ROW_H: f32 = 30.0;
pub const COMPARE_ROW_H: f32 = 30.0;
pub const DIALOG_ROW_H: f32 = 30.0;

#[derive(Debug, Clone)]
pub struct HistoryBranchLegend {
    pub branch_id: u64,
    pub rect: RectF,
}

#[derive(Debug, Clone)]
pub struct HistoryPreviewLayout {
    pub panel: RectF,
    pub title_rect: RectF,
    pub meta_rect: RectF,
    pub return_now_btn: Option<RectF>,
    pub compare_btn: RectF,
    pub undo_btn: Option<(u64, RectF)>,
    pub merge_btn: Option<(u64, RectF)>,
    pub pin_btn: Option<(u64, bool, RectF)>,
    pub restore_btn: Option<(u64, RectF)>,
    pub crumbs_rect: RectF,
    pub up_btn: RectF,
    pub table_header: RectF,
    pub viewport: RectF,
    pub footer: RectF,
    pub rows: Vec<(usize, RectF)>,
    pub content_height: f32,
    pub name_right: f32,
    pub date_left: f32,
    pub size_left: f32,
}

#[derive(Debug, Clone)]
pub struct HistoryTimelineLayout {
    pub panel: RectF,
    pub header: RectF,
    pub viewport: RectF,
    pub rows: Vec<(u64, RectF)>,
    pub content_height: f32,
    pub preview: HistoryPreviewLayout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryGraphControl {
    ZoomOut,
    ZoomIn,
    Fit,
    Fold,
    Locate,
}

#[derive(Debug, Clone)]
pub struct HistoryGraphLayout {
    pub panel: RectF,
    pub header: RectF,
    pub legend: Vec<HistoryBranchLegend>,
    pub viewport: RectF,
    pub nodes: Vec<(u64, RectF)>,
    pub edges: Vec<(u64, u64)>,
    pub controls: Vec<(HistoryGraphControl, RectF)>,
    pub content_height: f32,
    pub preview: HistoryPreviewLayout,
}

#[derive(Debug, Clone)]
pub struct HistoryCompareLayout {
    pub panel: RectF,
    pub from_card: RectF,
    pub from_prev: RectF,
    pub from_next: RectF,
    pub swap_btn: RectF,
    pub to_card: RectF,
    pub to_prev: RectF,
    pub to_next: RectF,
    pub summary_rect: RectF,
    pub table_header: RectF,
    pub viewport: RectF,
    pub footer: RectF,
    pub rows: Vec<(usize, RectF)>,
    pub content_height: f32,
    pub left_x: f32,
    pub mid_x: f32,
    pub right_x: f32,
    pub right_end: f32,
}

#[derive(Debug, Clone)]
pub struct HistoryDialogLayout {
    pub kind: HistoryDialogKind,
    pub title_rect: RectF,
    pub subtitle_rect: RectF,
    pub summary_rect: RectF,
    pub list: RectF,
    pub rows: Vec<(usize, RectF)>,
    pub content_height: f32,
    pub cancel_btn: RectF,
    pub confirm_btn: RectF,
    pub alt_btn: Option<RectF>,
    pub card: RectF,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryDialogKind {
    Restore,
    Merge,
    Gc,
    Git,
    Waiting,
    Recovery,
}

#[derive(Debug, Clone)]
pub enum HistoryModeLayout {
    Timeline(HistoryTimelineLayout),
    Branches(HistoryGraphLayout),
    Compare(HistoryCompareLayout),
}

#[derive(Debug, Clone)]
pub struct HistorySheetLayout {
    pub bounds: RectF,
    pub header: RectF,
    pub title_rect: RectF,
    pub subtitle_rect: RectF,
    pub close_btn: RectF,
    pub create_btn: RectF,
    pub gc_btn: RectF,
    pub git_btn: Option<RectF>,
    pub storage_rect: RectF,
    pub mode_tabs: Vec<(HistoryMode, RectF)>,
    pub body: RectF,
    pub footer: RectF,
    pub mode_layout: HistoryModeLayout,
    pub dialog: Option<HistoryDialogLayout>,
    pub tutorial: Option<HistoryTutorialLayout>,
    pub tutorial_btn: RectF,
}

#[derive(Debug, Clone)]
pub struct HistoryTutorialLayout {
    pub card: RectF,
    pub primary_btn: RectF,
    pub back_btn: RectF,
    pub reset_btn: RectF,
    pub exit_btn: RectF,
    pub progress_rect: RectF,
}

impl HistorySheetLayout {
    pub fn timeline(&self) -> Option<&HistoryTimelineLayout> {
        match &self.mode_layout {
            HistoryModeLayout::Timeline(layout) => Some(layout),
            _ => None,
        }
    }

    pub fn graph(&self) -> Option<&HistoryGraphLayout> {
        match &self.mode_layout {
            HistoryModeLayout::Branches(layout) => Some(layout),
            _ => None,
        }
    }

    pub fn compare(&self) -> Option<&HistoryCompareLayout> {
        match &self.mode_layout {
            HistoryModeLayout::Compare(layout) => Some(layout),
            _ => None,
        }
    }

    pub fn preview(&self) -> Option<&HistoryPreviewLayout> {
        match &self.mode_layout {
            HistoryModeLayout::Timeline(layout) => Some(&layout.preview),
            HistoryModeLayout::Branches(layout) => Some(&layout.preview),
            HistoryModeLayout::Compare(_) => None,
        }
    }
}

pub fn compute_history_sheet_layout(
    width: f32,
    _height: f32,
    toolbar_bottom: f32,
    status_top: f32,
    vm: &ViewModel,
) -> Option<HistorySheetLayout> {
    let ui = vm.history.as_ref()?;
    let bounds = RectF::new(
        12.0,
        toolbar_bottom + 4.0,
        (width - 12.0).max(12.0),
        (status_top - 4.0).max(toolbar_bottom + 4.0),
    );
    let header = RectF::new(
        bounds.left,
        bounds.top,
        bounds.right,
        (bounds.top + HISTORY_HEADER_H).min(bounds.bottom),
    );
    let footer = RectF::new(
        bounds.left + 16.0,
        (bounds.bottom - HISTORY_FOOTER_H).max(header.bottom),
        bounds.right - 16.0,
        bounds.bottom - 4.0,
    );
    let body = RectF::new(
        bounds.left + 16.0,
        (header.bottom + 4.0).min(footer.top),
        bounds.right - 16.0,
        (footer.top - 4.0).max(header.bottom + 4.0),
    );

    let close_btn = RectF::new(
        bounds.right - 44.0,
        bounds.top + 14.0,
        bounds.right - 16.0,
        bounds.top + 42.0,
    );
    let create_btn = RectF::new(
        bounds.right - 168.0,
        bounds.top + 64.0,
        bounds.right - 20.0,
        bounds.top + 98.0,
    );
    let gc_btn = RectF::new(
        create_btn.left - 8.0 - 104.0,
        bounds.top + 64.0,
        create_btn.left - 8.0,
        bounds.top + 98.0,
    );
    let git_btn = if ui.git.is_some() {
        let rect = RectF::new(
            gc_btn.left - 8.0 - 108.0,
            gc_btn.top,
            gc_btn.left - 8.0,
            gc_btn.bottom,
        );
        (rect.left > bounds.left + 324.0).then_some(rect)
    } else {
        None
    };
    let storage_rect = RectF::new(
        (close_btn.left - 455.0).max(bounds.left + 250.0),
        bounds.top + 18.0,
        close_btn.left - 10.0,
        bounds.top + 46.0,
    );
    let title_rect = RectF::new(
        bounds.left + 24.0,
        bounds.top + 12.0,
        (storage_rect.left - 12.0).max(bounds.left + 260.0),
        bounds.top + 40.0,
    );
    let subtitle_rect = RectF::new(
        bounds.left + 24.0,
        bounds.top + 39.0,
        (storage_rect.left - 12.0).max(bounds.left + 260.0),
        bounds.top + 61.0,
    );

    let mut mode_tabs = Vec::new();
    let mut tab_x = bounds.left + 24.0;
    for (mode, tab_w) in [
        (HistoryMode::Timeline, 92.0),
        (HistoryMode::Branches, 92.0),
        (HistoryMode::Compare, 92.0),
    ] {
        mode_tabs.push((
            mode,
            RectF::new(tab_x, bounds.top + 66.0, tab_x + tab_w, bounds.top + 98.0),
        ));
        tab_x += tab_w + 4.0;
    }

    let mode_layout = match ui.mode {
        HistoryMode::Timeline => HistoryModeLayout::Timeline(compute_timeline_layout(ui, body)),
        HistoryMode::Branches => HistoryModeLayout::Branches(compute_graph_layout(ui, body)),
        HistoryMode::Compare => HistoryModeLayout::Compare(compute_compare_layout(ui, body)),
    };
    let dialog = compute_history_dialog_layout(ui, bounds, ui.scroll_px);
    let tutorial = ui.tutorial.as_ref().map(|_| {
        let width = (bounds.width() - 40.0).clamp(320.0, 620.0);
        let height = (bounds.height() - 40.0).clamp(260.0, 430.0);
        let cx = bounds.left + bounds.width() * 0.5;
        let cy = bounds.top + bounds.height() * 0.5;
        let card = RectF::new(
            cx - width * 0.5,
            cy - height * 0.5,
            cx + width * 0.5,
            cy + height * 0.5,
        );
        let inner_left = card.left + 24.0;
        let inner_right = card.right - 24.0;
        let btn_y = card.bottom - 48.0;
        let primary_btn = RectF::new(inner_right - 182.0, btn_y, inner_right, btn_y + 32.0);
        let back_btn = RectF::new(inner_left, btn_y, inner_left + 76.0, btn_y + 32.0);
        let reset_btn = RectF::new(
            back_btn.right + 8.0,
            btn_y,
            back_btn.right + 8.0 + 96.0,
            btn_y + 32.0,
        );
        let exit_btn = RectF::new(
            inner_right - 92.0,
            card.top + 16.0,
            inner_right,
            card.top + 40.0,
        );
        let progress_rect = RectF::new(inner_left, card.top + 48.0, inner_right, card.top + 72.0);
        HistoryTutorialLayout {
            card,
            primary_btn,
            back_btn,
            reset_btn,
            exit_btn,
            progress_rect,
        }
    });
    let tutorial_btn = RectF::new(
        (sheet_footer_right(bounds) - 86.0).max(bounds.left + 240.0),
        (bounds.bottom - 34.0).max(bounds.top + 8.0),
        bounds.right - 20.0,
        (bounds.bottom - 10.0).max(bounds.top + 26.0),
    );

    Some(HistorySheetLayout {
        bounds,
        header,
        title_rect,
        subtitle_rect,
        close_btn,
        create_btn,
        gc_btn,
        git_btn,
        storage_rect,
        mode_tabs,
        body,
        footer,
        mode_layout,
        dialog,
        tutorial,
        tutorial_btn,
    })
}

fn sheet_footer_right(bounds: RectF) -> f32 {
    bounds.right - 16.0
}

fn compute_timeline_layout(ui: &HistoryUiState, body: RectF) -> HistoryTimelineLayout {
    let inner_w = body.width();
    let left_w = (inner_w * 0.43)
        .clamp(340.0, 560.0)
        .min((inner_w - 320.0).max(240.0));
    let panel = RectF::new(body.left, body.top, body.left + left_w, body.bottom);
    let preview_panel = RectF::new(
        (panel.right + 12.0).min(body.right),
        body.top,
        body.right,
        body.bottom,
    );
    let header = RectF::new(
        panel.left + 16.0,
        panel.top + 8.0,
        panel.right - 12.0,
        panel.top + 44.0,
    );
    let viewport = RectF::new(
        panel.left + 8.0,
        panel.top + 46.0,
        panel.right - 8.0,
        panel.bottom - 8.0,
    );
    let mut rows = Vec::new();
    let mut chain = ui.active_chain_chronological();
    chain.reverse();
    let content_height = 8.0 + chain.len() as f32 * TIMELINE_ROW_H + 8.0;
    for (index, id) in chain.iter().enumerate() {
        let top = viewport.top + 8.0 + index as f32 * TIMELINE_ROW_H - ui.scroll_px;
        if top + TIMELINE_ROW_H >= viewport.top && top <= viewport.bottom {
            let row = RectF::new(
                panel.left + 10.0,
                top,
                panel.right - 10.0,
                top + TIMELINE_ROW_H - 6.0,
            );
            rows.push((*id, row));
        }
    }
    let preview = compute_preview_layout(ui, preview_panel);
    HistoryTimelineLayout {
        panel,
        header,
        viewport,
        rows,
        content_height,
        preview,
    }
}

fn note_depths(overview: &HistoryOverview) -> HashMap<u64, u32> {
    // Kahn's algorithm avoids recursion even when the newest record comes first.
    let mut degree: HashMap<u64, usize> = overview.notes.iter().map(|n| (n.id, 0)).collect();
    let mut children: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut depths = HashMap::<u64, u32>::with_capacity(degree.len());
    let mut ready = Vec::new();
    for note in &overview.notes {
        let mut pending = 0;
        for parent in &note.parents {
            if degree.contains_key(parent) {
                children.entry(*parent).or_default().push(note.id);
                pending += 1;
            }
        }
        degree.insert(note.id, pending);
        if pending == 0 {
            ready.push(note.id);
        }
    }
    while let Some(id) = ready.pop() {
        let next = depths.entry(id).or_default().saturating_add(1);
        if let Some(ids) = children.get(&id) {
            for child in ids {
                let d = depths.entry(*child).or_default();
                *d = (*d).max(next);
                if let Some(n) = degree.get_mut(child) {
                    *n = n.saturating_sub(1);
                    if *n == 0 {
                        ready.push(*child);
                    }
                }
            }
        }
    }
    // Keep corrupt cyclic records inspectable without traversing the cycle.
    for note in &overview.notes {
        depths.entry(note.id).or_default();
    }
    depths
}

fn compute_graph_layout(ui: &HistoryUiState, body: RectF) -> HistoryGraphLayout {
    let inner_w = body.width();
    let left_w = (inner_w * 0.57)
        .clamp(380.0, 800.0)
        .min((inner_w - 320.0).max(280.0));
    let panel = RectF::new(body.left, body.top, body.left + left_w, body.bottom);
    let preview_panel = RectF::new(
        (panel.right + 12.0).min(body.right),
        body.top,
        body.right,
        body.bottom,
    );
    let header = RectF::new(
        panel.left + 16.0,
        panel.top + 8.0,
        panel.right - 16.0,
        panel.top + 38.0,
    );
    let legend = compute_legend(
        ui,
        RectF::new(
            panel.left + 16.0,
            panel.top + 38.0,
            panel.right - 16.0,
            panel.top + 66.0,
        ),
    );
    let viewport = RectF::new(
        panel.left + 8.0,
        panel.top + 68.0,
        panel.right - 8.0,
        panel.bottom - 8.0,
    );
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut content_height = viewport.height();
    let mut controls = Vec::new();
    let mut control_right = panel.right - 16.0;
    for (control, width) in [
        (HistoryGraphControl::Locate, 64.0),
        (HistoryGraphControl::Fold, 104.0),
        (HistoryGraphControl::Fit, 56.0),
        (HistoryGraphControl::ZoomIn, 30.0),
        (HistoryGraphControl::ZoomOut, 30.0),
    ] {
        let rect = RectF::new(
            control_right - width,
            panel.top + 11.0,
            control_right,
            panel.top + 35.0,
        );
        controls.push((control, rect));
        control_right -= width + 6.0;
    }
    let Some(overview) = &ui.overview else {
        return HistoryGraphLayout {
            panel,
            header,
            legend,
            viewport,
            nodes,
            edges,
            controls,
            content_height,
            preview: compute_preview_layout(ui, preview_panel),
        };
    };
    let depths = note_depths(overview);

    let folded_ids: Option<std::collections::HashSet<u64>> = if ui.graph_folded {
        overview
            .branches
            .iter()
            .find(|branch| branch.id == overview.current_branch)
            .map(|branch| ui.active_chain(branch.tip).into_iter().collect())
    } else {
        None
    };
    let mut groups: BTreeMap<u32, Vec<u64>> = BTreeMap::new();
    for note in &overview.notes {
        if folded_ids
            .as_ref()
            .is_some_and(|ids| !ids.contains(&note.id))
        {
            continue;
        }
        let depth = depths.get(&note.id).copied().unwrap_or(0);
        groups.entry(depth).or_default().push(note.id);
    }
    for ids in groups.values_mut() {
        ids.sort_unstable();
    }
    let max_depth = groups.keys().next_back().copied().unwrap_or(0);
    let max_group = groups.values().map(Vec::len).max().unwrap_or(1);
    let zoom = ui.graph_zoom.clamp(0.65, 1.8);
    let gap_x = 32.0f32 * zoom;
    let gap_y = 28.0f32 * zoom;
    let available_w = (viewport.width() - 24.0).max(100.0);
    let depth_count = max_depth as usize + 1;
    let base_fit = ((available_w / zoom) - max_depth as f32 * 32.0) / depth_count as f32;
    let node_w = base_fit.clamp(118.0, 230.0) * zoom;
    let step_x = node_w + gap_x;
    let node_h = (GRAPH_NODE_H * zoom).max(44.0);
    let total_w = node_w + max_depth as f32 * step_x;
    let start_x = if total_w <= available_w {
        viewport.left + ((viewport.width() - total_w) * 0.5).max(8.0) + ui.graph_pan_x
    } else {
        let depth = ui
            .selected_note
            .and_then(|id| depths.get(&id))
            .copied()
            .unwrap_or(max_depth);
        let right_limit = viewport.left + 12.0;
        let left_limit = (viewport.right - 12.0 - total_w).min(right_limit);

        let focus = viewport.left + (viewport.width() - node_w) * 0.5 - depth as f32 * step_x;
        (focus.clamp(left_limit, right_limit) + ui.graph_pan_x).clamp(left_limit, right_limit)
    };
    let raw_content_h = max_group as f32 * (node_h + gap_y) + gap_y * 2.0;
    content_height = (raw_content_h + 24.0).max(viewport.height());
    let focus_y = ui
        .selected_note
        .and_then(|id| {
            let row = groups.get(depths.get(&id)?)?;
            let index = row.binary_search(&id).ok()?;
            Some(((max_group - row.len()) as f32 * 0.5 + index as f32) * (node_h + gap_y))
        })
        .unwrap_or_default();
    let overflow = (content_height - viewport.height()).max(0.0);
    let anchor = (focus_y - viewport.height() * 0.5 + node_h * 0.5).clamp(0.0, overflow);
    let top_offset =
        viewport.top + 12.0 - (anchor - ui.graph_pan_y + ui.scroll_px).clamp(0.0, overflow);
    let positions: HashMap<u64, RectF> = groups
        .iter()
        .flat_map(|(depth, ids)| {
            let slot_offset = (max_group - ids.len()) as f32 * (node_h + gap_y) * 0.5;
            ids.iter().enumerate().map(move |(slot, id)| {
                let x = start_x + *depth as f32 * step_x;
                let y = top_offset + slot_offset + slot as f32 * (node_h + gap_y);
                (*id, RectF::new(x, y, x + node_w, y + node_h))
            })
        })
        .collect();
    for note in &overview.notes {
        if let Some(rect) = positions.get(&note.id) {
            if rect.bottom >= viewport.top
                && rect.top <= viewport.bottom
                && rect.right >= viewport.left
                && rect.left <= viewport.right
            {
                nodes.push((note.id, *rect));
            }
        }
    }
    let visible: std::collections::HashSet<_> = nodes.iter().map(|(id, _)| *id).collect();
    for note in &overview.notes {
        if visible.contains(&note.id) {
            for parent in &note.parents {
                if visible.contains(parent) {
                    edges.push((*parent, note.id));
                }
            }
        }
    }
    HistoryGraphLayout {
        panel,
        header,
        legend,
        viewport,
        nodes,
        edges,
        controls,
        content_height,
        preview: compute_preview_layout(ui, preview_panel),
    }
}

fn compute_legend(ui: &HistoryUiState, area: RectF) -> Vec<HistoryBranchLegend> {
    let Some(overview) = &ui.overview else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut x = area.left;
    for branch in &overview.branches {
        let label_len = branch_label_len(branch, ui);
        let w = (label_len * 7.0 + 34.0).clamp(86.0, 156.0);
        if x + w > area.right + 8.0 {
            break;
        }
        out.push(HistoryBranchLegend {
            branch_id: branch.id,
            rect: RectF::new(x, area.top + 4.0, x + w, area.top + 26.0),
        });
        x += w + 8.0;
    }
    out
}

fn branch_label_len(branch: &core_state::HistoryBranchView, ui: &HistoryUiState) -> f32 {
    let base = match branch.kind {
        HistoryBranchKind::Main => "当前方案",
        HistoryBranchKind::Alternative => "另一种方案",
        HistoryBranchKind::Manual => branch.name.as_str(),
    };
    let _ = ui;
    base.chars().count() as f32
}

fn compute_preview_layout(ui: &HistoryUiState, panel: RectF) -> HistoryPreviewLayout {
    let left = panel.left + 16.0;
    let right = panel.right - 16.0;
    let selected = ui.selected();
    let is_current = selected.is_some_and(|note| note.is_current);
    let return_now_btn = if selected.is_some() && !is_current {
        Some(RectF::new(
            right - 88.0,
            panel.top + 32.0,
            right,
            panel.top + 56.0,
        ))
    } else {
        None
    };
    let title_rect = RectF::new(left, panel.top + 9.0, right, panel.top + 35.0);
    let meta_rect = RectF::new(
        left,
        panel.top + 34.0,
        return_now_btn.map_or(right, |rect| rect.left - 8.0),
        panel.top + 58.0,
    );
    let action_y = panel.top + 64.0;
    let compare_btn = RectF::new(left, action_y, left + 92.0, action_y + 32.0);

    let restore_w = 124.0f32;
    let restore_btn = if is_current {
        None
    } else {
        selected.map(|note| {
            (
                note.id,
                RectF::new(right - restore_w, action_y, right, action_y + 32.0),
            )
        })
    };
    let restore_left = restore_btn.map_or(right, |(_, rect)| rect.left);
    let mut cursor = compare_btn.right + 8.0;
    let mut undo_btn = None;
    let mut merge_btn = None;
    if let Some(note) = selected {
        if note.has_undo_point() {
            if let Some(target) = note.auto_point {
                if cursor + 108.0 <= restore_left - 8.0 {
                    undo_btn = Some((
                        target,
                        RectF::new(cursor, action_y, cursor + 108.0, action_y + 32.0),
                    ));
                    cursor += 108.0 + 8.0;
                }
            }
        }
        if !is_current && cursor + 112.0 <= restore_left - 8.0 {
            merge_btn = Some((
                note.id,
                RectF::new(cursor, action_y, cursor + 112.0, action_y + 32.0),
            ));
            cursor += 112.0 + 8.0;
        }
    }
    let pin_btn = selected.and_then(|note| {
        if cursor + 92.0 <= restore_left - 8.0 {
            Some((
                note.id,
                note.pinned,
                RectF::new(cursor, action_y, cursor + 92.0, action_y + 32.0),
            ))
        } else {
            None
        }
    });

    let crumbs_rect = RectF::new(left, panel.top + 104.0, right, panel.top + 134.0);
    let up_btn = RectF::new(left, panel.top + 106.0, left + 26.0, panel.top + 132.0);
    let table_header = RectF::new(
        panel.left + 8.0,
        panel.top + 140.0,
        panel.right - 8.0,
        panel.top + 168.0,
    );
    let footer = RectF::new(left, panel.bottom - 28.0, right, panel.bottom - 5.0);
    let viewport = RectF::new(
        panel.left + 8.0,
        table_header.bottom,
        panel.right - 8.0,
        (footer.top - 2.0).max(table_header.bottom),
    );
    let date_w = if viewport.width() >= 440.0 {
        126.0
    } else {
        0.0
    };
    let size_w = 78.0f32.min(viewport.width() * 0.2);
    let size_left = viewport.right - size_w - 6.0;
    let date_left = if date_w > 0.0 {
        size_left - date_w - 4.0
    } else {
        size_left
    };
    let name_right = if date_w > 0.0 {
        date_left - 4.0
    } else {
        size_left - 4.0
    };
    let content_height = 4.0 + ui.preview_rows.len() as f32 * PREVIEW_ROW_H + 4.0;
    let mut rows = Vec::new();
    for (index, _) in ui.preview_rows.iter().enumerate() {
        let top = viewport.top + 4.0 + index as f32 * PREVIEW_ROW_H - ui.preview_scroll_px;
        if top + PREVIEW_ROW_H >= viewport.top && top <= viewport.bottom {
            rows.push((
                index,
                RectF::new(
                    viewport.left + 2.0,
                    top,
                    viewport.right - 2.0,
                    top + PREVIEW_ROW_H,
                ),
            ));
        }
    }
    HistoryPreviewLayout {
        panel,
        title_rect,
        meta_rect,
        return_now_btn,
        compare_btn,
        undo_btn,
        merge_btn,
        pin_btn,
        restore_btn,
        crumbs_rect,
        up_btn,
        table_header,
        viewport,
        footer,
        rows,
        content_height,
        name_right,
        date_left,
        size_left,
    }
}

fn compute_compare_layout(ui: &HistoryUiState, panel: RectF) -> HistoryCompareLayout {
    let usable = (panel.width() - 32.0).max(100.0);
    let picker_w = ((usable - 48.0 - 56.0) * 0.5).clamp(190.0, 420.0);
    let left = panel.left + 16.0;
    let from_card = RectF::new(left, panel.top + 14.0, left + picker_w, panel.top + 54.0);
    let swap_btn = RectF::new(
        from_card.right + 8.0,
        panel.top + 18.0,
        from_card.right + 40.0,
        panel.top + 50.0,
    );
    let to_left = swap_btn.right + 8.0;
    let to_card = RectF::new(
        to_left,
        panel.top + 14.0,
        to_left + picker_w,
        panel.top + 54.0,
    );
    let summary_rect = RectF::new(
        (to_card.right + 16.0).min(panel.right - 16.0),
        panel.top + 14.0,
        panel.right - 16.0,
        panel.top + 54.0,
    );
    let from_prev = RectF::new(
        from_card.left + 4.0,
        from_card.top + 6.0,
        from_card.left + 32.0,
        from_card.bottom - 6.0,
    );
    let from_next = RectF::new(
        from_card.right - 32.0,
        from_card.top + 6.0,
        from_card.right - 4.0,
        from_card.bottom - 6.0,
    );
    let to_prev = RectF::new(
        to_card.left + 4.0,
        to_card.top + 6.0,
        to_card.left + 32.0,
        to_card.bottom - 6.0,
    );
    let to_next = RectF::new(
        to_card.right - 32.0,
        to_card.top + 6.0,
        to_card.right - 4.0,
        to_card.bottom - 6.0,
    );
    let table_header = RectF::new(
        panel.left + 8.0,
        panel.top + 64.0,
        panel.right - 8.0,
        panel.top + 98.0,
    );
    let footer = RectF::new(
        panel.left + 16.0,
        panel.bottom - 28.0,
        panel.right - 16.0,
        panel.bottom - 5.0,
    );
    let viewport = RectF::new(
        panel.left + 8.0,
        table_header.bottom,
        panel.right - 8.0,
        (footer.top - 2.0).max(table_header.bottom),
    );
    let content_height = 6.0 + ui.compare_rows.len() as f32 * COMPARE_ROW_H + 6.0;
    let mut rows = Vec::new();
    for (index, _) in ui.compare_rows.iter().enumerate() {
        let top = viewport.top + 6.0 + index as f32 * COMPARE_ROW_H - ui.scroll_px;
        if top + COMPARE_ROW_H >= viewport.top && top <= viewport.bottom {
            rows.push((
                index,
                RectF::new(
                    viewport.left + 2.0,
                    top,
                    viewport.right - 2.0,
                    top + COMPARE_ROW_H,
                ),
            ));
        }
    }
    let left_x = viewport.left + 40.0;
    let mid_x = viewport.left + viewport.width() * 0.5 + 8.0;
    let right_x = mid_x + 34.0;
    let right_end = viewport.right - 12.0;
    HistoryCompareLayout {
        panel,
        from_card,
        from_prev,
        from_next,
        swap_btn,
        to_card,
        to_prev,
        to_next,
        summary_rect,
        table_header,
        viewport,
        footer,
        rows,
        content_height,
        left_x,
        mid_x,
        right_x,
        right_end,
    }
}

pub fn compute_history_dialog_layout(
    ui: &HistoryUiState,
    sheet: RectF,
    scroll_px: f32,
) -> Option<HistoryDialogLayout> {
    let (kind, list_len) = if let Some(recovery) = &ui.recovery {
        (HistoryDialogKind::Recovery, recovery.changes.len())
    } else if let Some(plan) = &ui.restore_plan {
        (HistoryDialogKind::Restore, plan.rows.len())
    } else if let Some(plan) = &ui.merge_plan {
        (HistoryDialogKind::Merge, plan.rows.len())
    } else if ui.gc_plan.is_some() {
        (HistoryDialogKind::Gc, 0)
    } else if ui.git_write_dialog && ui.git.is_some() {
        (HistoryDialogKind::Git, 0)
    } else if matches!(
        ui.busy,
        Some(HistoryBusy::PlanningRestore | HistoryBusy::PlanningMerge | HistoryBusy::PlanningGc)
    ) {
        (HistoryDialogKind::Waiting, 0)
    } else {
        return None;
    };

    let card_w: f32 = (match kind {
        HistoryDialogKind::Waiting => 430.0,
        HistoryDialogKind::Gc => 520.0,
        HistoryDialogKind::Git => 600.0,
        HistoryDialogKind::Merge => 650.0,
        HistoryDialogKind::Restore => 620.0,
        HistoryDialogKind::Recovery => 680.0,
    } as f32)
        .min((sheet.width() - 24.0).max(260.0));
    let desired_h: f32 = match kind {
        HistoryDialogKind::Waiting => 190.0,
        HistoryDialogKind::Gc => 390.0,
        HistoryDialogKind::Git => 330.0,
        HistoryDialogKind::Merge | HistoryDialogKind::Restore => 580.0,
        HistoryDialogKind::Recovery => 600.0,
    };
    let card_h = desired_h.min((sheet.height() - 24.0).max(150.0));
    let cx = sheet.left + sheet.width() * 0.5;
    let cy = sheet.top + sheet.height() * 0.5;
    let card = RectF::new(
        cx - card_w * 0.5,
        cy - card_h * 0.5,
        cx + card_w * 0.5,
        cy + card_h * 0.5,
    );
    let left = card.left + 24.0;
    let right = card.right - 24.0;
    let title_rect = RectF::new(left, card.top + 16.0, right, card.top + 46.0);
    let subtitle_rect = RectF::new(left, card.top + 44.0, right, card.top + 72.0);
    let summary_rect = RectF::new(left, card.top + 78.0, right, card.top + 134.0);
    let btn_y = card.bottom - 48.0;
    let cancel_w = 92.0;
    let confirm_w = match kind {
        HistoryDialogKind::Gc => 152.0,
        HistoryDialogKind::Git => 150.0,
        HistoryDialogKind::Waiting => 0.0,
        _ => 150.0,
    };
    let cancel_btn = RectF::new(right - cancel_w, btn_y, right, btn_y + 32.0);
    let confirm_btn = if confirm_w > 0.0 {
        RectF::new(
            cancel_btn.left - 8.0 - confirm_w,
            btn_y,
            cancel_btn.left - 8.0,
            btn_y + 32.0,
        )
    } else {
        RectF::new(cancel_btn.left, btn_y, cancel_btn.left, btn_y + 32.0)
    };
    let alt_btn = if kind == HistoryDialogKind::Recovery
        || kind == HistoryDialogKind::Gc
        || kind == HistoryDialogKind::Git
        || (kind == HistoryDialogKind::Restore
            && ui.restore_plan.as_ref().is_some_and(|plan| !plan.is_noop()))
        || (kind == HistoryDialogKind::Merge
            && ui
                .merge_plan
                .as_ref()
                .is_some_and(|plan| !plan.conflicts.is_empty()))
    {
        let alt_w = if kind == HistoryDialogKind::Git {
            172.0
        } else if kind == HistoryDialogKind::Gc {
            178.0
        } else {
            138.0
        };
        Some(RectF::new(
            confirm_btn.left - 8.0 - alt_w,
            btn_y,
            confirm_btn.left - 8.0,
            btn_y + 32.0,
        ))
    } else {
        None
    };

    let list_top = card.top + 142.0;
    let list_bottom = (btn_y - 14.0).max(list_top);
    let list = RectF::new(left - 6.0, list_top, right + 6.0, list_bottom);
    let content_height = 6.0 + list_len as f32 * DIALOG_ROW_H + 6.0;
    let mut rows = Vec::new();
    for index in 0..list_len {
        let top = list.top + 6.0 + index as f32 * DIALOG_ROW_H - scroll_px;
        if top + DIALOG_ROW_H >= list.top && top <= list.bottom {
            rows.push((
                index,
                RectF::new(list.left + 4.0, top, list.right - 4.0, top + DIALOG_ROW_H),
            ));
        }
    }
    Some(HistoryDialogLayout {
        kind,
        title_rect,
        subtitle_rect,
        summary_rect,
        list,
        rows,
        content_height,
        cancel_btn,
        confirm_btn,
        alt_btn,
        card,
    })
}

pub fn history_hit_test(
    layout: &WindowLayout,
    vm: &ViewModel,
    x: f32,
    y: f32,
) -> Option<HitTarget> {
    let sheet = compute_history_sheet_layout(
        layout.width,
        layout.height,
        layout.toolbar.bounds.bottom,
        layout.status_bar.bounds.top,
        vm,
    )?;
    let ui = vm.history.as_ref()?;
    if let Some(tutorial) = &sheet.tutorial {
        if !tutorial.card.contains(x, y) {
            return None;
        }
        if tutorial.exit_btn.contains(x, y) {
            return Some(HitTarget::HistoryTutorialExit);
        }
        if tutorial.back_btn.contains(x, y) {
            return Some(HitTarget::HistoryTutorialBack);
        }
        if tutorial.reset_btn.contains(x, y) {
            return Some(HitTarget::HistoryTutorialReset);
        }
        if tutorial.primary_btn.contains(x, y) {
            return Some(
                if ui.tutorial.as_ref().is_some_and(|state| state.completed) {
                    HitTarget::HistoryTutorialReset
                } else {
                    HitTarget::HistoryTutorialAdvance
                },
            );
        }
        return None;
    }
    if let Some(dialog) = &sheet.dialog {
        if !dialog.card.contains(x, y) {
            return None;
        }
        if dialog.kind == HistoryDialogKind::Waiting {
            if dialog.cancel_btn.contains(x, y) {
                return Some(HitTarget::HistoryCancelDialog);
            }
            return None;
        }
        if dialog.kind == HistoryDialogKind::Recovery {
            if dialog.cancel_btn.contains(x, y) {
                return Some(HitTarget::HistoryRecoveryExport);
            }
            if dialog.confirm_btn.contains(x, y) {
                return Some(HitTarget::HistoryRecoveryRetry);
            }
            if dialog.alt_btn.is_some_and(|alt| alt.contains(x, y)) {
                return Some(HitTarget::HistoryRecoveryAccept);
            }
            return None;
        }
        if dialog.kind == HistoryDialogKind::Git {
            if dialog.cancel_btn.contains(x, y) {
                return Some(HitTarget::HistoryCancelDialog);
            }
            if dialog.confirm_btn.contains(x, y) {
                return Some(HitTarget::HistoryGitStageAll);
            }
            if dialog.alt_btn.is_some_and(|alt| alt.contains(x, y)) {
                return Some(HitTarget::HistoryGitUnstageAll);
            }
            return None;
        }
        if dialog.cancel_btn.contains(x, y) {
            return Some(HitTarget::HistoryCancelDialog);
        }
        if dialog.kind == HistoryDialogKind::Restore
            && dialog.alt_btn.is_some_and(|alt| alt.contains(x, y))
        {
            return Some(HitTarget::HistorySaveAs);
        }
        if dialog.kind == HistoryDialogKind::Gc
            && dialog.alt_btn.is_some_and(|alt| alt.contains(x, y))
        {
            return Some(HitTarget::HistoryToggleGcForgetLinks);
        }
        if let Some(alt) = dialog.alt_btn {
            if alt.contains(x, y) {
                return Some(HitTarget::HistoryConfirmDialogAlt);
            }
        }
        if dialog.confirm_btn.contains(x, y) {
            return match dialog.kind {
                HistoryDialogKind::Restore => Some(HitTarget::HistoryConfirmRestore),
                HistoryDialogKind::Merge => {
                    let policy = if ui
                        .merge_plan
                        .as_ref()
                        .is_some_and(|plan| plan.conflicts.is_empty())
                    {
                        HistoryMergeChoice::Clean
                    } else {
                        HistoryMergeChoice::KeepCurrent
                    };
                    Some(HitTarget::HistoryConfirmMerge { policy })
                }
                HistoryDialogKind::Gc => Some(HitTarget::HistoryConfirmGc),
                HistoryDialogKind::Git => None,
                HistoryDialogKind::Waiting => None,
                HistoryDialogKind::Recovery => None,
            };
        }
        return None;
    }

    if sheet.close_btn.contains(x, y) {
        return Some(HitTarget::HistoryClose);
    }
    if sheet.tutorial_btn.contains(x, y) {
        return Some(HitTarget::HistoryTutorialOpen);
    }
    if !ui.busy.is_some_and(HistoryBusy::blocks_sheet) {
        if sheet.create_btn.contains(x, y) {
            return Some(HitTarget::HistoryCreatePoint);
        }
        if sheet.gc_btn.contains(x, y) {
            return Some(HitTarget::HistoryRequestGc);
        }
        if sheet.git_btn.is_some_and(|rect| rect.contains(x, y)) {
            return Some(HitTarget::HistoryOpenGitActions);
        }
        for (mode, rect) in &sheet.mode_tabs {
            if rect.contains(x, y) {
                return Some(HitTarget::HistoryModeTab { mode: *mode });
            }
        }
    }
    if ui.busy == Some(HistoryBusy::PlanningRestore)
        || ui.busy == Some(HistoryBusy::PlanningMerge)
        || ui.busy == Some(HistoryBusy::PlanningGc)
    {
        return None;
    }

    match &sheet.mode_layout {
        HistoryModeLayout::Timeline(timeline) => {
            for (id, rect) in &timeline.rows {
                if rect.contains(x, y) {
                    return Some(HitTarget::HistoryNote { snapshot_id: *id });
                }
            }
            history_preview_hit_test(&timeline.preview, ui, x, y)
        }
        HistoryModeLayout::Branches(graph) => {
            for (control, rect) in &graph.controls {
                if rect.contains(x, y) {
                    return Some(match control {
                        HistoryGraphControl::ZoomOut => HitTarget::HistoryGraphZoomOut,
                        HistoryGraphControl::ZoomIn => HitTarget::HistoryGraphZoomIn,
                        HistoryGraphControl::Fit => HitTarget::HistoryGraphFit,
                        HistoryGraphControl::Fold => HitTarget::HistoryGraphFold,
                        HistoryGraphControl::Locate => HitTarget::HistoryGraphLocateCurrent,
                    });
                }
            }
            for (id, rect) in &graph.nodes {
                if rect.contains(x, y) {
                    return Some(HitTarget::HistoryNote { snapshot_id: *id });
                }
            }
            history_preview_hit_test(&graph.preview, ui, x, y)
        }
        HistoryModeLayout::Compare(compare) => {
            if compare.from_prev.contains(x, y) {
                return Some(HitTarget::HistoryCompareStep {
                    side: HistoryCompareSide::From,
                    delta: -1,
                });
            }
            if compare.from_next.contains(x, y) {
                return Some(HitTarget::HistoryCompareStep {
                    side: HistoryCompareSide::From,
                    delta: 1,
                });
            }
            if compare.to_prev.contains(x, y) {
                return Some(HitTarget::HistoryCompareStep {
                    side: HistoryCompareSide::To,
                    delta: -1,
                });
            }
            if compare.to_next.contains(x, y) {
                return Some(HitTarget::HistoryCompareStep {
                    side: HistoryCompareSide::To,
                    delta: 1,
                });
            }
            if compare.swap_btn.contains(x, y) {
                return Some(HitTarget::HistoryCompareSwap);
            }
            None
        }
    }
}

fn history_preview_hit_test(
    preview: &HistoryPreviewLayout,
    ui: &HistoryUiState,
    x: f32,
    y: f32,
) -> Option<HitTarget> {
    if preview
        .return_now_btn
        .is_some_and(|rect| rect.contains(x, y))
    {
        return Some(HitTarget::HistoryReturnNow);
    }
    if preview.compare_btn.contains(x, y) {
        return Some(HitTarget::HistoryCompareWithCurrent);
    }
    if let Some((target, rect)) = preview.undo_btn {
        if rect.contains(x, y) {
            return Some(HitTarget::HistoryUndo { target });
        }
    }
    if let Some((other, rect)) = preview.merge_btn {
        if rect.contains(x, y) {
            return Some(HitTarget::HistoryMerge { other });
        }
    }
    if let Some((snapshot_id, _, rect)) = preview.pin_btn {
        if rect.contains(x, y) {
            return Some(HitTarget::HistoryTogglePin { snapshot_id });
        }
    }
    if let Some((target, rect)) = preview.restore_btn {
        if rect.contains(x, y) {
            return Some(HitTarget::HistoryRestore { target });
        }
    }
    if !ui.preview_folder.is_empty() && preview.up_btn.contains(x, y) {
        return Some(HitTarget::HistoryPreviewParent);
    }
    for (index, rect) in &preview.rows {
        if rect.contains(x, y) {
            return Some(HitTarget::HistoryPreviewRow { index: *index });
        }
    }
    None
}

/// Returns the scroll area under the pointer and the content/viewport heights for the wheel
/// handler. Dialog scrolling uses the main scroll channel (its modal owns input).
pub fn history_scroll_metrics(
    width: f32,
    height: f32,
    toolbar_bottom: f32,
    status_top: f32,
    vm: &ViewModel,
    x: f32,
    y: f32,
) -> Option<(core_state::HistoryScrollArea, f32, f32)> {
    let sheet = compute_history_sheet_layout(width, height, toolbar_bottom, status_top, vm)?;
    if let Some(dialog) = &sheet.dialog {
        return Some((
            core_state::HistoryScrollArea::Main,
            dialog.list.height(),
            dialog.content_height,
        ));
    }
    match &sheet.mode_layout {
        HistoryModeLayout::Timeline(timeline) => {
            if timeline.preview.panel.contains(x, y) {
                Some((
                    core_state::HistoryScrollArea::Preview,
                    timeline.preview.viewport.height(),
                    timeline.preview.content_height,
                ))
            } else {
                Some((
                    core_state::HistoryScrollArea::Main,
                    timeline.viewport.height(),
                    timeline.content_height,
                ))
            }
        }
        HistoryModeLayout::Branches(graph) => {
            if graph.preview.panel.contains(x, y) {
                Some((
                    core_state::HistoryScrollArea::Preview,
                    graph.preview.viewport.height(),
                    graph.preview.content_height,
                ))
            } else {
                Some((
                    core_state::HistoryScrollArea::Main,
                    graph.viewport.height(),
                    graph.content_height,
                ))
            }
        }
        HistoryModeLayout::Compare(compare) => Some((
            core_state::HistoryScrollArea::Main,
            compare.viewport.height(),
            compare.content_height,
        )),
    }
}

/// Helper used by the gallery and paint code to find a note's primary branch color bucket.
pub fn branch_color_index(overview: &HistoryOverview, branch_id: u64) -> usize {
    overview
        .branches
        .iter()
        .position(|branch| branch.id == branch_id)
        .unwrap_or(0)
}

pub fn branch_display_name(
    lang: crate::i18n::UiLang,
    branch: &core_state::HistoryBranchView,
    time_suffix: Option<&str>,
) -> String {
    let base = match branch.kind {
        HistoryBranchKind::Main => crate::i18n::history_main_plan(lang).to_owned(),
        HistoryBranchKind::Alternative => crate::i18n::history_another_plan(lang).to_owned(),
        HistoryBranchKind::Manual => branch.name.clone(),
    };
    let resolved = if base.is_empty() {
        match branch.kind {
            HistoryBranchKind::Manual => crate::i18n::history_main_plan(lang).to_owned(),
            _ => crate::i18n::history_another_plan(lang).to_owned(),
        }
    } else {
        base
    };
    match time_suffix {
        Some(suffix) if branch.kind != HistoryBranchKind::Main && !suffix.is_empty() => {
            format!("{resolved} · {suffix}")
        }
        _ => resolved,
    }
}

pub fn note_is_restore_like(note: &HistoryNoteView) -> bool {
    matches!(note.kind, HistoryNoteKind::Restore | HistoryNoteKind::Merge)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{compute_window_layout, hit_test};
    use core_model::VfsPath;
    use core_state::{
        Action, AppState, HistoryBranchView, HistoryChangeCounts, HistoryDiffKind, HistoryDiffRow,
        HistoryGcPlanView, HistoryMergePlanView, HistoryNoteKind, HistoryRestorePlanView,
        HistoryStorageView,
    };

    fn note(id: u64, parents: Vec<u64>, current: bool) -> HistoryNoteView {
        HistoryNoteView {
            id,
            parents,
            title: format!("记录 {id}"),
            subtitle: "说明".into(),
            time_label: "今天 12:00".into(),
            created_ms: id as i64,
            kind: if id == 1 {
                HistoryNoteKind::Initial
            } else if id == 3 {
                HistoryNoteKind::RestorePoint
            } else {
                HistoryNoteKind::Change
            },
            is_current: current,
            pinned: false,
            restored_from: None,
            auto_point: None,
            merged_from: None,
            counts: HistoryChangeCounts::default(),
        }
    }

    fn overview() -> HistoryOverview {
        HistoryOverview {
            root_label: "D:/Photos".into(),
            current_branch: 1,
            notes: vec![
                note(1, Vec::new(), false),
                note(2, vec![1], true),
                note(3, vec![1], false),
            ],
            branches: vec![
                HistoryBranchView {
                    id: 1,
                    name: String::new(),
                    kind: HistoryBranchKind::Main,
                    tip: 2,
                    created_ms: 1,
                },
                HistoryBranchView {
                    id: 2,
                    name: String::new(),
                    kind: HistoryBranchKind::Alternative,
                    tip: 3,
                    created_ms: 3,
                },
            ],
            storage: HistoryStorageView::default(),
        }
    }

    #[test]
    fn fractional_zoom_at_fit_boundary_keeps_layout_finite() {
        for width in 900..1200 {
            let ui = HistoryUiState {
                overview: Some(overview()),
                graph_zoom: 1.15,
                ..Default::default()
            };
            let graph = compute_graph_layout(&ui, RectF::new(0.0, 0.0, width as f32, 680.0));
            assert!(!graph.nodes.is_empty());
            assert!(graph.nodes.iter().all(|(_, rect)| rect.left.is_finite()));
        }
    }

    #[test]
    fn long_graph_keeps_keyboard_selection_visible() {
        let mut history = overview();
        history.notes = (1..=100)
            .rev()
            .map(|i| note(i, if i == 1 { vec![] } else { vec![i - 1] }, i == 100))
            .collect();
        let ui = HistoryUiState {
            overview: Some(history),
            selected_note: Some(1),
            ..Default::default()
        };
        let graph = compute_graph_layout(&ui, RectF::new(0.0, 0.0, 1300.0, 680.0));
        assert!(graph.nodes.iter().any(|(id, _)| *id == 1));
        assert!(graph.nodes.len() < 12);
        assert!(graph.edges.len() < 12);
    }

    #[test]
    fn reverse_ordered_hundred_thousand_notes_use_bounded_stack() {
        let mut history = overview();
        history.notes = (1..=100_000)
            .rev()
            .map(|i| note(i, if i == 1 { vec![] } else { vec![i - 1] }, i == 100_000))
            .collect();
        assert_eq!(note_depths(&history).get(&100_000), Some(&99_999));
        let ui = HistoryUiState {
            overview: Some(history),
            selected_note: Some(50_000),
            ..Default::default()
        };
        assert_eq!(ui.active_chain(100_000).len(), 100_000);
        let graph = compute_graph_layout(&ui, RectF::new(0.0, 0.0, 1300.0, 680.0));
        assert!(graph.nodes.iter().any(|(id, _)| *id == 50_000));
        assert!(graph.nodes.len() < 12 && graph.edges.len() < 12);
    }

    fn loaded_state() -> AppState {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("D:/Photos"),
            VfsPath::volumes_root(),
            None,
        );
        let _ = state.dispatch(Action::OpenHistory);
        let _ = state.dispatch(Action::HistoryOverviewLoaded(Box::new(overview())));
        state
    }

    fn sheet_for(vm: &ViewModel) -> Result<(WindowLayout, HistorySheetLayout), &'static str> {
        let window = compute_window_layout(1380.0, 840.0, vm);
        let sheet = compute_history_sheet_layout(
            window.width,
            window.height,
            window.toolbar.bounds.bottom,
            window.status_bar.bounds.top,
            vm,
        )
        .ok_or("history sheet layout")?;
        Ok((window, sheet))
    }

    fn center(rect: RectF) -> (f32, f32) {
        (
            (rect.left + rect.right) * 0.5,
            (rect.top + rect.bottom) * 0.5,
        )
    }

    #[test]
    fn toolbar_history_button_and_timeline_nodes_are_hit_testable(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut state = loaded_state();
        let vm = state.view_model();
        let (window, _) = sheet_for(&vm)?;
        let (hx, hy) = center(window.toolbar.btn_history);
        assert_eq!(
            hit_test(&window, &vm, hx, hy),
            Some(HitTarget::ToggleHistory)
        );

        let (_, sheet) = sheet_for(&vm)?;
        let timeline = sheet.timeline().ok_or("timeline mode")?;
        assert_eq!(timeline.rows.len(), 2);
        let (nx, ny) = center(timeline.rows[0].1);
        assert_eq!(
            hit_test(&window, &vm, nx, ny),
            Some(HitTarget::HistoryNote { snapshot_id: 2 })
        );
        let (tx, ty) = center(sheet.mode_tabs[1].1);
        assert_eq!(
            hit_test(&window, &vm, tx, ty),
            Some(HitTarget::HistoryModeTab {
                mode: HistoryMode::Branches
            })
        );

        // Selecting a historical node only changes preview state.
        let _ = state.dispatch(Action::HistorySelectNote(1));
        let vm = state.view_model();
        let (window, sheet) = sheet_for(&vm)?;
        let preview = sheet.preview().ok_or("preview available")?;
        let (rx, ry) = center(preview.restore_btn.ok_or("restore on old node")?.1);
        assert_eq!(
            hit_test(&window, &vm, rx, ry),
            Some(HitTarget::HistoryRestore { target: 1 })
        );
        Ok(())
    }

    #[test]
    fn branch_nodes_offer_preview_restore_and_merge_targets(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut state = loaded_state();
        let _ = state.dispatch(Action::SetHistoryMode(HistoryMode::Branches));
        let _ = state.dispatch(Action::HistorySelectNote(3));
        let vm = state.view_model();
        let (window, sheet) = sheet_for(&vm)?;
        let graph = sheet.graph().ok_or("branch layout")?;
        assert_eq!(graph.nodes.len(), 3);
        assert_eq!(graph.edges.len(), 2);
        let (nx, ny) = center(
            graph
                .nodes
                .iter()
                .find(|(id, _)| *id == 3)
                .ok_or("alt node")?
                .1,
        );
        assert_eq!(
            hit_test(&window, &vm, nx, ny),
            Some(HitTarget::HistoryNote { snapshot_id: 3 })
        );
        let preview = &graph.preview;
        assert!(preview.merge_btn.is_some());
        let (mx, my) = center(preview.merge_btn.ok_or("merge button")?.1);
        assert_eq!(
            hit_test(&window, &vm, mx, my),
            Some(HitTarget::HistoryMerge { other: 3 })
        );
        let pin = preview.pin_btn.ok_or("pin button")?;
        assert_eq!(pin.0, 3);
        let (px, py) = center(pin.2);
        assert_eq!(
            hit_test(&window, &vm, px, py),
            Some(HitTarget::HistoryTogglePin { snapshot_id: 3 })
        );
        let (rx, ry) = center(preview.restore_btn.ok_or("restore button")?.1);
        assert_eq!(
            hit_test(&window, &vm, rx, ry),
            Some(HitTarget::HistoryRestore { target: 3 })
        );
        Ok(())
    }

    #[test]
    fn compare_controls_select_both_time_points() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = loaded_state();
        let _ = state.dispatch(Action::SetHistoryMode(HistoryMode::Compare));
        let vm = state.view_model();
        let (window, sheet) = sheet_for(&vm)?;
        let compare = sheet.compare().ok_or("compare layout")?;
        assert_eq!(compare.rows.len(), 0);
        let (fx, fy) = center(compare.from_next);
        assert_eq!(
            hit_test(&window, &vm, fx, fy),
            Some(HitTarget::HistoryCompareStep {
                side: HistoryCompareSide::From,
                delta: 1
            })
        );
        let (sx, sy) = center(compare.swap_btn);
        assert_eq!(
            hit_test(&window, &vm, sx, sy),
            Some(HitTarget::HistoryCompareSwap)
        );
        let (tx, ty) = center(compare.to_prev);
        assert_eq!(
            hit_test(&window, &vm, tx, ty),
            Some(HitTarget::HistoryCompareStep {
                side: HistoryCompareSide::To,
                delta: -1
            })
        );
        Ok(())
    }

    #[test]
    fn restore_and_merge_dialogs_are_modal_and_expose_real_actions(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut state = loaded_state();
        let _ = state.dispatch(Action::HistorySelectNote(1));
        let _ = state.dispatch(Action::HistoryRequestRestore { target: 1 });
        let vm = state.view_model();
        let (window, sheet) = sheet_for(&vm)?;
        let waiting = sheet
            .dialog
            .as_ref()
            .ok_or("waiting modal while planning")?;
        assert_eq!(waiting.kind, HistoryDialogKind::Waiting);
        let (cx, cy) = center(waiting.cancel_btn);
        assert_eq!(
            hit_test(&window, &vm, cx, cy),
            Some(HitTarget::HistoryCancelDialog)
        );
        // Background timeline is blocked by the modal.
        let (nx, ny) = center(sheet.timeline().ok_or("timeline")?.rows[0].1);
        assert_eq!(hit_test(&window, &vm, nx, ny), None);

        let _ = state.dispatch(Action::HistoryRestorePlanReady(Box::new(
            HistoryRestorePlanView {
                target: 1,
                target_title: "初始状态".into(),
                target_time: "今天 12:00".into(),
                target_kind: HistoryNoteKind::Initial,
                target_is_auto_point: false,
                rows: vec![HistoryDiffRow {
                    kind: Some(HistoryDiffKind::Modified),
                    path: "a.txt".into(),
                    size_before: Some(1),
                    size_after: Some(2),
                    ..HistoryDiffRow::default()
                }],
                counts: HistoryChangeCounts {
                    modified: 1,
                    ..HistoryChangeCounts::default()
                },
                unchanged: 2,
                target_file_count: 3,
                target_bytes: 100,
                ..HistoryRestorePlanView::default()
            },
        )));
        let vm = state.view_model();
        let (window, sheet) = sheet_for(&vm)?;
        let dialog = sheet.dialog.as_ref().ok_or("restore impact dialog")?;
        assert_eq!(dialog.kind, HistoryDialogKind::Restore);
        let (confirm_x, confirm_y) = center(dialog.confirm_btn);
        assert_eq!(
            hit_test(&window, &vm, confirm_x, confirm_y),
            Some(HitTarget::HistoryConfirmRestore)
        );
        let (cancel_x, cancel_y) = center(dialog.cancel_btn);
        assert_eq!(
            hit_test(&window, &vm, cancel_x, cancel_y),
            Some(HitTarget::HistoryCancelDialog)
        );
        assert_eq!(
            hit_test(&window, &vm, dialog.card.left - 10.0, confirm_y),
            None
        );
        let _ = state.dispatch(Action::HistoryCancelDialog);

        let _ = state.dispatch(Action::HistoryRequestMerge { other: 3 });
        let _ = state.dispatch(Action::HistoryMergePlanReady(Box::new(
            HistoryMergePlanView {
                other: 3,
                other_title: "另一种方案".into(),
                current_title: "记录 2".into(),
                conflicts: vec!["a.txt".into()],
                counts: HistoryChangeCounts {
                    modified: 1,
                    ..HistoryChangeCounts::default()
                },
                ..HistoryMergePlanView::default()
            },
        )));
        let vm = state.view_model();
        let (window, sheet) = sheet_for(&vm)?;
        let dialog = sheet.dialog.as_ref().ok_or("merge dialog")?;
        assert_eq!(dialog.kind, HistoryDialogKind::Merge);
        let (confirm_x, confirm_y) = center(dialog.confirm_btn);
        assert_eq!(
            hit_test(&window, &vm, confirm_x, confirm_y),
            Some(HitTarget::HistoryConfirmMerge {
                policy: HistoryMergeChoice::KeepCurrent
            })
        );
        let alt = dialog
            .alt_btn
            .ok_or("conflicting merge exposes other-side button")?;
        let (alt_x, alt_y) = center(alt);
        assert_eq!(
            hit_test(&window, &vm, alt_x, alt_y),
            Some(HitTarget::HistoryConfirmDialogAlt)
        );
        Ok(())
    }

    #[test]
    fn scroll_metrics_match_long_lists_and_overflow_clamps(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("D:/Photos"),
            VfsPath::volumes_root(),
            None,
        );
        let _ = state.dispatch(Action::OpenHistory);
        let mut many = overview();
        let mut parent = 2;
        for id in 4..=30 {
            many.notes.push(note(id, vec![parent], false));
            parent = id;
        }
        many.notes[1].is_current = false;
        many.notes.push(note(31, vec![parent], true));
        many.branches[0].tip = 31;
        let _ = state.dispatch(Action::HistoryOverviewLoaded(Box::new(many)));
        let vm = state.view_model();
        let (window, sheet) = sheet_for(&vm)?;
        let timeline = sheet.timeline().ok_or("timeline")?;
        assert!(timeline.content_height > timeline.viewport.height());
        let (area, view_h, content_h) = history_scroll_metrics(
            window.width,
            window.height,
            window.toolbar.bounds.bottom,
            window.status_bar.bounds.top,
            &vm,
            timeline.panel.left + 30.0,
            timeline.panel.top + 80.0,
        )
        .ok_or("scroll metrics")?;
        assert_eq!(area, core_state::HistoryScrollArea::Main);
        assert_eq!(view_h, timeline.viewport.height());
        assert_eq!(content_h, timeline.content_height);
        Ok(())
    }

    #[test]
    fn gc_dialog_exposes_explicit_forget_undo_links_toggle(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut state = loaded_state();
        let _ = state.dispatch(Action::HistoryRequestGc);
        let _ = state.dispatch(Action::HistoryGcPlanReady(Box::new(HistoryGcPlanView {
            reclaimable_bytes: 4096,
            snapshots: 2,
            trees: 2,
            blobs: 1,
            cleared_undo_links: 1,
            forget_undo_links: false,
        })));
        let vm = state.view_model();
        let (window, sheet) = sheet_for(&vm)?;
        let dialog = sheet.dialog.as_ref().ok_or("gc dialog")?;
        assert_eq!(dialog.kind, HistoryDialogKind::Gc);
        let alt = dialog.alt_btn.ok_or("gc forget-links toggle")?;
        let (x, y) = center(alt);
        assert_eq!(
            hit_test(&window, &vm, x, y),
            Some(HitTarget::HistoryToggleGcForgetLinks)
        );
        Ok(())
    }

    #[test]
    fn viewing_an_old_note_exposes_return_now_without_covering_compare(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut state = loaded_state();
        let _ = state.dispatch(Action::HistorySelectNote(1));
        let vm = state.view_model();
        let (window, sheet) = sheet_for(&vm)?;
        let preview = &sheet.timeline().ok_or("timeline")?.preview;
        let button = preview.return_now_btn.ok_or("return now button")?;
        let (x, y) = center(button);
        assert_eq!(
            hit_test(&window, &vm, x, y),
            Some(HitTarget::HistoryReturnNow)
        );
        let (compare_x, compare_y) = center(preview.compare_btn);
        assert_eq!(
            hit_test(&window, &vm, compare_x, compare_y),
            Some(HitTarget::HistoryCompareWithCurrent)
        );
        Ok(())
    }

    #[test]
    fn git_summary_opens_explicit_stage_actions_dialog() -> Result<(), Box<dyn std::error::Error>> {
        let mut state = loaded_state();
        let summary = core_state::HistoryGitSummary {
            branch: Some("main".into()),
            head_short: "abc12345".into(),
            staged: 1,
            unstaged: 1,
            untracked: 1,
            conflicted: 0,
            recent: Vec::new(),
        };
        let _ = state.dispatch(Action::HistoryGitProbeFinished {
            summary: Some(Box::new(summary)),
            error: None,
        });
        let vm = state.view_model();
        let (window, sheet) = sheet_for(&vm)?;
        let btn = sheet.git_btn.ok_or("git actions button")?;
        let (x, y) = center(btn);
        assert_eq!(
            hit_test(&window, &vm, x, y),
            Some(HitTarget::HistoryOpenGitActions)
        );
        let _ = state.dispatch(Action::HistoryOpenGitActions);
        let vm = state.view_model();
        let (window, sheet) = sheet_for(&vm)?;
        let dialog = sheet.dialog.as_ref().ok_or("git dialog")?;
        assert_eq!(dialog.kind, HistoryDialogKind::Git);
        for (rect, target) in [
            (dialog.confirm_btn, HitTarget::HistoryGitStageAll),
            (
                dialog.alt_btn.ok_or("unstage button")?,
                HitTarget::HistoryGitUnstageAll,
            ),
            (dialog.cancel_btn, HitTarget::HistoryCancelDialog),
        ] {
            let (x, y) = center(rect);
            assert_eq!(hit_test(&window, &vm, x, y), Some(target));
        }
        Ok(())
    }
    #[test]
    fn tutorial_overlay_hijacks_clicks_and_footer_reopens_it(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut state = loaded_state();
        let _ = state.dispatch(Action::HistoryTutorialStart);
        let vm = state.view_model();
        let (window, sheet) = sheet_for(&vm)?;
        let tutorial = sheet.tutorial.as_ref().ok_or("tutorial layout")?;
        assert!(tutorial.progress_rect.bottom + 4.0 <= tutorial.card.top + 80.0);
        for (rect, target) in [
            (tutorial.primary_btn, HitTarget::HistoryTutorialAdvance),
            (tutorial.back_btn, HitTarget::HistoryTutorialBack),
            (tutorial.reset_btn, HitTarget::HistoryTutorialReset),
            (tutorial.exit_btn, HitTarget::HistoryTutorialExit),
        ] {
            let (x, y) = center(rect);
            assert_eq!(hit_test(&window, &vm, x, y), Some(target));
        }
        let (x, y) = center(tutorial.card);
        assert_eq!(
            hit_test(&window, &vm, x, y),
            None,
            "overlay blocks underlying history clicks"
        );
        let (x, y) = center(sheet.tutorial_btn);
        assert_eq!(hit_test(&window, &vm, x, y), None);
        let _ = state.dispatch(Action::HistoryTutorialExit);
        let vm = state.view_model();
        let (window, sheet) = sheet_for(&vm)?;
        assert!(sheet.tutorial.is_none());
        let (x, y) = center(sheet.tutorial_btn);
        assert_eq!(
            hit_test(&window, &vm, x, y),
            Some(HitTarget::HistoryTutorialOpen)
        );
        Ok(())
    }
}
