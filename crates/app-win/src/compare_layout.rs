//! Pure DIP geometry and hit-testing for the compare / merge sheet.

use core_state::{CompareCategory, ViewModel};

use crate::layout::{HitTarget, RectF, WindowLayout};

pub const COMPARE_ROW_HEIGHT: f32 = 26.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareHit {
    Close,
    Swap,
    Scan,
    CancelScan,
    ToggleUnmatched,
    Category(Option<CompareCategory>),
    Row(usize),
    PrevPage,
    NextPage,
    LocateSource,
    LocateTarget,
    PlanStart,
    CancelPlan,
    ConfirmMerge,
    CancelMerge,
}

#[derive(Debug, Clone)]
pub struct CompareSheetLayout {
    pub bounds: RectF,
    pub title: RectF,
    pub subtitle: RectF,
    pub close: RectF,
    pub source_box: RectF,
    pub target_box: RectF,
    pub arrow: RectF,
    pub swap: RectF,
    pub question: RectF,
    pub scan: RectF,
    pub cancel_scan: Option<RectF>,
    pub filter_toggle: RectF,
    pub status: RectF,
    pub footer_status: RectF,
    pub category_tabs: Vec<(Option<CompareCategory>, RectF)>,
    pub list: RectF,
    pub rows: Vec<(usize, RectF)>,
    pub empty_text: RectF,
    pub pager: RectF,
    pub prev_page: RectF,
    pub next_page: RectF,
    pub page_label: RectF,
    pub detail: RectF,
    pub locate_source: RectF,
    pub locate_target: RectF,
    pub plan_box: RectF,
    pub output_field: RectF,
    pub plan_button: RectF,
    pub plan_text: RectF,
    pub plan_confirm: RectF,
    pub plan_cancel: RectF,
}

pub fn compute_compare_sheet_layout(
    width: f32,
    _height: f32,
    toolbar_bottom: f32,
    status_top: f32,
    vm: &ViewModel,
) -> Option<CompareSheetLayout> {
    let ui = vm.compare.as_ref()?;
    let bounds = RectF::new(
        16.0,
        toolbar_bottom + 8.0,
        (width - 16.0).max(16.0),
        (status_top - 8.0).max(toolbar_bottom + 8.0),
    );
    let left = bounds.left + 20.0;
    let right = (bounds.right - 20.0).max(left + 80.0);
    let mid = (left + right) * 0.5;

    let compact = (status_top - toolbar_bottom) < 640.0;
    let title = if compact {
        RectF::new(left, bounds.top + 8.0, right - 40.0, bounds.top + 30.0)
    } else {
        RectF::new(left, bounds.top + 12.0, right - 40.0, bounds.top + 38.0)
    };
    let subtitle = if compact {
        RectF::new(left, bounds.top + 30.0, right - 40.0, bounds.top + 30.0)
    } else {
        RectF::new(left, bounds.top + 36.0, right - 40.0, bounds.top + 56.0)
    };
    let close = if compact {
        RectF::new(
            bounds.right - 44.0,
            bounds.top + 8.0,
            bounds.right - 16.0,
            bounds.top + 36.0,
        )
    } else {
        RectF::new(
            bounds.right - 44.0,
            bounds.top + 12.0,
            bounds.right - 16.0,
            bounds.top + 40.0,
        )
    };

    let path_top = bounds.top + if compact { 32.0 } else { 64.0 };
    let path_height = if compact { 34.0 } else { 46.0 };
    let source_box = RectF::new(left, path_top, mid - 8.0, path_top + path_height);
    let arrow = RectF::new(mid - 8.0, path_top, mid + 8.0, path_top + path_height);
    let target_box = RectF::new(mid + 8.0, path_top, right - 40.0, path_top + path_height);
    let swap = RectF::new(
        right - 32.0,
        path_top + if compact { 2.0 } else { 6.0 },
        right,
        path_top + if compact { 30.0 } else { 38.0 },
    );

    let question_top = path_top + path_height + if compact { 4.0 } else { 8.0 };
    let question_height = if compact { 18.0 } else { 22.0 };
    let question = RectF::new(left, question_top, right, question_top + question_height);
    let controls_top = question_top + question_height + if compact { 2.0 } else { 6.0 };
    let control_height = if compact { 26.0 } else { 30.0 };
    let scan = RectF::new(
        left,
        controls_top,
        left + 112.0,
        controls_top + control_height,
    );
    let cancel_scan = matches!(ui.phase, core_state::ComparePhase::Scanning).then(|| {
        RectF::new(
            scan.right + 8.0,
            controls_top,
            scan.right + 8.0 + 68.0,
            controls_top + control_height,
        )
    });
    let filter_left = cancel_scan.map_or(scan.right + 8.0, |rect| rect.right + 8.0);
    let filter_toggle = RectF::new(
        filter_left,
        controls_top,
        (filter_left + 188.0).min(right),
        controls_top + control_height,
    );
    let status = RectF::new(
        (filter_toggle.right + 12.0).min(right),
        controls_top,
        right,
        controls_top + control_height,
    );

    let tabs_top = controls_top + control_height + if compact { 4.0 } else { 8.0 };
    let tab_height = if compact { 24.0 } else { 26.0 };
    let gap = 4.0;
    let tab_width = ((right - left - gap * 5.0) / 6.0).clamp(48.0, 92.0);
    let mut category_tabs = Vec::with_capacity(6);
    let mut tab_x = left;
    for category in [None].into_iter().chain(CompareCategory::ALL.map(Some)) {
        category_tabs.push((
            category,
            RectF::new(tab_x, tabs_top, tab_x + tab_width, tabs_top + tab_height),
        ));
        tab_x += tab_width + gap;
    }
    let list_top = tabs_top + tab_height + if compact { 4.0 } else { 6.0 };

    // Bottom-up regions keep the footer usable at every window height. The compact
    // branch is for high-DPI windows where the same physical window has fewer DIPs.
    let status_line = RectF::new(
        left,
        bounds.bottom - if compact { 22.0 } else { 24.0 },
        right,
        bounds.bottom - 4.0,
    );
    let available = (status_line.top - list_top).max(1.0);
    let plan_height = if compact {
        (available * 0.42).clamp(50.0, 88.0)
    } else {
        (available * 0.42).clamp(64.0, 160.0)
    };
    let detail_height = if compact { 24.0 } else { 42.0 };
    let pager_height = if compact { 18.0 } else { 22.0 };
    let plan_box = RectF::new(
        left,
        status_line.top - 8.0 - plan_height,
        right,
        status_line.top - 8.0,
    );
    let detail = RectF::new(
        left,
        plan_box.top - 8.0 - detail_height,
        right,
        plan_box.top - 8.0,
    );
    let pager = RectF::new(left, detail.top - pager_height, right, detail.top - 2.0);
    let list = RectF::new(left, list_top, right, (pager.top - 4.0).max(list_top));
    let prev_page = RectF::new(
        pager.right - 128.0,
        pager.top,
        pager.right - 68.0,
        pager.bottom,
    );
    let next_page = RectF::new(pager.right - 64.0, pager.top, pager.right, pager.bottom);
    let page_label = RectF::new(
        (prev_page.left - 150.0).max(pager.left),
        pager.top,
        prev_page.left - 6.0,
        pager.bottom,
    );

    let visible_rows = ui.visible_rows();
    let row_height = if visible_rows.is_empty() {
        COMPARE_ROW_HEIGHT
    } else {
        (list.height() / visible_rows.len() as f32).clamp(10.0, COMPARE_ROW_HEIGHT)
    };
    let mut rows = Vec::new();
    if matches!(
        ui.phase,
        core_state::ComparePhase::Result
            | core_state::ComparePhase::ScanFailed
            | core_state::ComparePhase::ScanCancelled
            | core_state::ComparePhase::Planning
            | core_state::ComparePhase::PlanReady
            | core_state::ComparePhase::PlanFailed
            | core_state::ComparePhase::PlanCancelled
            | core_state::ComparePhase::Merging
            | core_state::ComparePhase::MergeCancelling
            | core_state::ComparePhase::Merged
            | core_state::ComparePhase::MergeFailed
            | core_state::ComparePhase::MergeCancelled
    ) {
        for (position, index) in visible_rows.iter().enumerate() {
            let top = list.top + position as f32 * row_height;
            rows.push((
                *index,
                RectF::new(list.left, top, list.right, top + row_height),
            ));
        }
    }

    let locate_inset = if compact { 2.0 } else { 6.0 };
    let locate_height = if compact { 20.0 } else { 28.0 };
    let locate_source = RectF::new(
        right - 172.0,
        detail.top + locate_inset,
        right - 88.0,
        detail.top + locate_inset + locate_height,
    );
    let locate_target = RectF::new(
        right - 84.0,
        detail.top + locate_inset,
        right,
        detail.top + locate_inset + locate_height,
    );

    let plan_header_height = if compact { 24.0 } else { 28.0 };
    let plan_button = RectF::new(
        right - 104.0,
        plan_box.top,
        right,
        plan_box.top + plan_header_height,
    );
    let output_field = RectF::new(
        left,
        plan_box.top,
        (plan_button.left - 8.0).max(left + 60.0),
        plan_box.top + plan_header_height,
    );
    let plan_text = RectF::new(
        left,
        plan_box.top + plan_header_height + 4.0,
        right,
        (plan_box.bottom - if compact { 26.0 } else { 30.0 })
            .max(plan_box.top + plan_header_height + 8.0),
    );
    let confirm_height = if compact { 22.0 } else { 26.0 };
    let plan_confirm = RectF::new(
        right - 132.0,
        plan_box.bottom - confirm_height,
        right,
        plan_box.bottom,
    );
    let plan_cancel = RectF::new(
        plan_confirm.left - 92.0,
        plan_box.bottom - confirm_height,
        plan_confirm.left - 8.0,
        plan_box.bottom,
    );

    Some(CompareSheetLayout {
        bounds,
        title,
        subtitle,
        close,
        source_box,
        target_box,
        arrow,
        swap,
        question,
        scan,
        cancel_scan,
        filter_toggle,
        status,
        footer_status: status_line,
        category_tabs,
        list,
        rows,
        empty_text: RectF::new(list.left, list.top + 8.0, list.right, list.top + 34.0),
        pager,
        prev_page,
        next_page,
        page_label,
        detail,
        locate_source,
        locate_target,
        plan_box,
        output_field,
        plan_button,
        plan_text,
        plan_confirm,
        plan_cancel,
    })
}

pub fn compare_hit_test(
    layout: &WindowLayout,
    vm: &ViewModel,
    x: f32,
    y: f32,
) -> Option<HitTarget> {
    let sheet = compute_compare_sheet_layout(
        layout.width,
        layout.height,
        layout.toolbar.bounds.bottom,
        layout.status_bar.bounds.top,
        vm,
    )?;
    let ui = vm.compare.as_ref()?;
    if sheet.close.contains(x, y) {
        return Some(HitTarget::Compare(CompareHit::Close));
    }
    if sheet.swap.contains(x, y) {
        return Some(HitTarget::Compare(CompareHit::Swap));
    }
    if sheet.scan.contains(x, y) {
        return Some(HitTarget::Compare(CompareHit::Scan));
    }
    if sheet.cancel_scan.is_some_and(|rect| rect.contains(x, y)) {
        return Some(HitTarget::Compare(CompareHit::CancelScan));
    }
    if sheet.filter_toggle.contains(x, y) {
        return Some(HitTarget::Compare(CompareHit::ToggleUnmatched));
    }
    for (category, rect) in &sheet.category_tabs {
        if rect.contains(x, y) {
            return Some(HitTarget::Compare(CompareHit::Category(*category)));
        }
    }
    for (index, rect) in &sheet.rows {
        if rect.contains(x, y) {
            return Some(HitTarget::Compare(CompareHit::Row(*index)));
        }
    }
    if sheet.prev_page.contains(x, y) {
        return Some(HitTarget::Compare(CompareHit::PrevPage));
    }
    if sheet.next_page.contains(x, y) {
        return Some(HitTarget::Compare(CompareHit::NextPage));
    }
    if ui.selected().is_some() {
        if sheet.locate_source.contains(x, y) {
            return Some(HitTarget::Compare(CompareHit::LocateSource));
        }
        if sheet.locate_target.contains(x, y)
            && ui.selected().and_then(|row| row.target.as_ref()).is_some()
        {
            return Some(HitTarget::Compare(CompareHit::LocateTarget));
        }
    }
    if sheet.plan_button.contains(x, y) {
        return Some(HitTarget::Compare(CompareHit::PlanStart));
    }
    if ui.phase == core_state::ComparePhase::PlanReady && sheet.plan_confirm.contains(x, y) {
        return Some(HitTarget::Compare(CompareHit::ConfirmMerge));
    }
    if matches!(
        ui.phase,
        core_state::ComparePhase::Merging | core_state::ComparePhase::MergeCancelling
    ) && sheet.plan_cancel.contains(x, y)
    {
        return Some(HitTarget::Compare(CompareHit::CancelMerge));
    }
    if ui.phase == core_state::ComparePhase::Planning && sheet.plan_cancel.contains(x, y) {
        return Some(HitTarget::Compare(CompareHit::CancelPlan));
    }
    if sheet.bounds.contains(x, y) {
        return None;
    }
    None
}
