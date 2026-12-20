//! Pure DIP geometry and hit-testing for the opt-in file-dialog assistant sheet.

use core_state::{AssistantTab, ViewModel};

use crate::layout::RectF;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssistantHit {
    Close,
    ToggleEnabled,
    Tab(AssistantTab),
    EnumerateDialogs,
    DialogCandidate(usize),
    Detach,
    Place(usize),
    JumpToPlace(usize),
    QuickImage,
    LoadPlace,
    NavigateSelectedPlace,
    CopySelectedPlacePath,
    LoadRecent,
    BrowseFile(usize),
    BrowsePrev,
    BrowseNext,
    AddSelectedToStaging,
    Staged(usize),
    RemoveStaged,
    ClearStaged,
    RecheckStaged,
    DragStaged,
    FillSelectedStaged,
    PasteImage,
    GenerateTempPng,
    DragTempPng,
    UseTempPng,
    DiscardImage,
}

#[derive(Debug, Clone)]
pub struct AssistantSheetLayout {
    pub bounds: RectF,
    pub title: RectF,
    pub subtitle: RectF,
    pub close: RectF,
    pub toggle_check: RectF,
    pub toggle_label: RectF,
    pub tabs: Vec<(AssistantTab, RectF)>,
    pub body: RectF,
    pub footer: RectF,
    pub enumerate: RectF,
    pub dialog_info: RectF,
    pub candidate_rows: Vec<(usize, RectF)>,
    pub detach: RectF,
    pub places_title: RectF,
    pub place_rows: Vec<(usize, RectF)>,
    pub load_place: RectF,
    pub navigate_place: RectF,
    pub copy_place: RectF,
    pub load_recent: RectF,
    pub browse_header: RectF,
    pub browse_rows: Vec<(usize, RectF)>,
    pub browse_prev: RectF,
    pub browse_next: RectF,
    pub browse_page: RectF,
    pub add_staged: RectF,
    pub staging_rows: Vec<(usize, RectF)>,
    pub remove_staged: RectF,
    pub clear_staged: RectF,
    pub recheck_staged: RectF,
    pub drag_staged: RectF,
    pub fill_staged: RectF,
    pub paste_image: RectF,
    pub preview: RectF,
    pub image_info: RectF,
    pub generate_png: RectF,
    pub temp_info: RectF,
    pub drag_temp: RectF,
    pub use_temp: RectF,
    pub discard_image: RectF,
}

fn rect(left: f32, top: f32, width: f32, height: f32) -> RectF {
    RectF::new(left, top, left + width, top + height)
}

pub fn compute_assistant_sheet_layout(
    width: f32,
    toolbar_bottom: f32,
    status_top: f32,
    vm: &ViewModel,
) -> Option<AssistantSheetLayout> {
    let ui = &vm.dialog_assistant;
    if !ui.open {
        return None;
    }
    let bounds = RectF::new(
        16.0,
        toolbar_bottom + 8.0,
        (width - 16.0).max(16.0),
        (status_top - 8.0).max(toolbar_bottom + 8.0),
    );
    let left = bounds.left + 20.0;
    let right = (bounds.right - 20.0).max(left + 80.0);
    let compact = (status_top - toolbar_bottom) < 640.0;
    let title_top = bounds.top + if compact { 8.0 } else { 12.0 };
    let title = RectF::new(left, title_top, right - 40.0, title_top + 26.0);
    let subtitle = if compact {
        RectF::new(left, title_top + 26.0, right - 40.0, title_top + 26.0)
    } else {
        RectF::new(left, title_top + 24.0, right - 40.0, title_top + 46.0)
    };
    let close = RectF::new(
        bounds.right - 44.0,
        title_top,
        bounds.right - 16.0,
        title_top + 28.0,
    );
    let toggle_top = bounds.top + if compact { 32.0 } else { 62.0 };
    let toggle_check = RectF::new(left, toggle_top + 4.0, left + 18.0, toggle_top + 22.0);
    let toggle_label = RectF::new(
        toggle_check.right + 8.0,
        toggle_top,
        right,
        toggle_top + 26.0,
    );
    let tabs_top = bounds.top + if compact { 62.0 } else { 96.0 };
    let tab_height = if compact { 26.0 } else { 30.0 };
    let mut tabs = Vec::new();
    let mut tab_x = left;
    for tab in AssistantTab::ALL {
        tabs.push((
            tab,
            RectF::new(tab_x, tabs_top, tab_x + 104.0, tabs_top + tab_height),
        ));
        tab_x += 108.0;
    }
    let footer = RectF::new(
        left,
        bounds.bottom - if compact { 24.0 } else { 28.0 },
        right,
        bounds.bottom - 6.0,
    );
    let body_top = tabs_top + tab_height + if compact { 4.0 } else { 8.0 };
    let body = RectF::new(left, body_top, right, (footer.top - 6.0).max(body_top));

    let mut layout = AssistantSheetLayout {
        bounds,
        title,
        subtitle,
        close,
        toggle_check,
        toggle_label,
        tabs,
        body,
        footer,
        enumerate: RectF::default(),
        dialog_info: RectF::default(),
        candidate_rows: Vec::new(),
        detach: RectF::default(),
        places_title: RectF::default(),
        place_rows: Vec::new(),
        load_place: RectF::default(),
        navigate_place: RectF::default(),
        copy_place: RectF::default(),
        load_recent: RectF::default(),
        browse_header: RectF::default(),
        browse_rows: Vec::new(),
        browse_prev: RectF::default(),
        browse_next: RectF::default(),
        browse_page: RectF::default(),
        add_staged: RectF::default(),
        staging_rows: Vec::new(),
        remove_staged: RectF::default(),
        clear_staged: RectF::default(),
        recheck_staged: RectF::default(),
        drag_staged: RectF::default(),
        fill_staged: RectF::default(),
        paste_image: RectF::default(),
        preview: RectF::default(),
        image_info: RectF::default(),
        generate_png: RectF::default(),
        temp_info: RectF::default(),
        drag_temp: RectF::default(),
        use_temp: RectF::default(),
        discard_image: RectF::default(),
    };
    if !ui.enabled {
        return Some(layout);
    }

    match ui.tab {
        AssistantTab::Places => {
            let top = body.top;
            layout.enumerate = rect(
                left,
                top,
                if ui.attached.is_some() {
                    right - left - 80.0
                } else {
                    120.0
                },
                28.0,
            );
            layout.dialog_info = if ui.attached.is_some() {
                RectF::new(left, top + 32.0, right, top + 54.0)
            } else {
                RectF::new(left + 128.0, top, right, top + 28.0)
            };
            layout.detach = rect(right - 72.0, top, 72.0, 28.0);
            let candidates = if ui.attached.is_some() {
                0
            } else {
                ui.candidates.len().min(if compact { 1 } else { 3 })
            };
            let mut y = top + if ui.attached.is_some() { 56.0 } else { 34.0 };
            for index in 0..candidates {
                layout
                    .candidate_rows
                    .push((index, RectF::new(left, y, right, y + 24.0)));
                y += 24.0;
            }
            y += 4.0;
            layout.places_title = if compact {
                RectF::new(left, y, right, y)
            } else {
                RectF::new(left, y, right, y + 18.0)
            };
            let place_rows = ui.places.len().min(4);
            y += if compact { 2.0 } else { 20.0 };
            let place_height = if compact { 22.0 } else { 26.0 };
            for index in 0..place_rows {
                layout
                    .place_rows
                    .push((index, RectF::new(left, y, right, y + place_height)));
                y += place_height;
            }
            y += 4.0;
            let action_gap = 4.0;
            let load_w = 96.0_f32.min((right - left) * 0.34);
            let nav_w = 108.0_f32.min((right - left) * 0.36);
            let copy_w = (right - left - load_w - nav_w - action_gap * 2.0).max(72.0);
            layout.load_place = rect(left, y, load_w, 28.0);
            layout.navigate_place = rect(left + load_w + action_gap, y, nav_w, 28.0);
            layout.copy_place = rect(left + load_w + nav_w + action_gap * 2.0, y, copy_w, 28.0);
            y += 38.0;
            layout.browse_header = RectF::new(left, y, (right - 142.0).max(left), y + 18.0);
            layout.load_recent = rect(right - 136.0, y - 4.0, 136.0, 26.0);
            let list_top = y + 26.0;
            let visible = ui.browse.visible_files();
            let row_height = ((body.bottom - list_top - 36.0) / 4.0).clamp(16.0, 24.0);
            for (position, index) in visible.iter().enumerate() {
                let row_top = list_top + position as f32 * row_height;
                layout.browse_rows.push((
                    *index,
                    RectF::new(left, row_top, right, row_top + row_height),
                ));
            }
            let pager_top = list_top + 4.0 * row_height + 6.0;
            layout.browse_page = RectF::new(
                (right - 292.0).max(left + 140.0),
                pager_top,
                right - 136.0,
                pager_top + 22.0,
            );
            layout.browse_prev = rect(right - 130.0, pager_top, 62.0, 22.0);
            layout.browse_next = rect(right - 62.0, pager_top, 62.0, 22.0);
            layout.add_staged = rect(left, pager_top, 130.0, 26.0);
        }
        AssistantTab::Staging => {
            let mut y = body.top;
            let count = ui.staging.len().min(8);
            for index in 0..count {
                layout
                    .staging_rows
                    .push((index, RectF::new(left, y, right, y + 24.0)));
                y += 24.0;
            }
            y = y.max(body.top + 32.0) + 8.0;
            layout.remove_staged = rect(left, y, 110.0, 28.0);
            layout.clear_staged = rect(left + 116.0, y, 80.0, 28.0);
            layout.recheck_staged = rect(left + 202.0, y, 126.0, 28.0);
            y += 34.0;
            let drag_w = 150.0_f32.min((right - left) * 0.46);
            layout.drag_staged = rect(left, y, drag_w, 28.0);
            let fill_w = (right - left - drag_w - 6.0).max(120.0);
            layout.fill_staged = rect(left + drag_w + 6.0, y, fill_w, 28.0);
        }
        AssistantTab::Image => {
            let top = body.top;
            layout.paste_image = rect(left, top, 252.0, 30.0);
            let preview_height = if compact { 80.0 } else { 220.0 };
            layout.preview = rect(left, top + 36.0, 320.0, preview_height);
            let preview_bottom = top + 36.0 + preview_height;
            let info_height = if compact { 38.0 } else { 52.0 };
            layout.image_info = RectF::new(
                left,
                preview_bottom + 6.0,
                right,
                preview_bottom + 6.0 + info_height,
            );
            let after = layout.image_info.bottom + 4.0;
            layout.generate_png = rect(left, after, 162.0, 30.0);
            layout.temp_info = RectF::new(left, after + 34.0, right, after + 54.0);
            let buttons_top = after + 58.0;
            layout.drag_temp = rect(left, buttons_top, 150.0, 30.0);
            let use_w = (right - left - 156.0).max(120.0);
            layout.use_temp = rect(left + 156.0, buttons_top, use_w, 30.0);
            layout.discard_image = rect(left, buttons_top + 34.0, 110.0, 30.0);
        }
    }
    Some(layout)
}

pub fn assistant_window_hit_test(
    width: f32,
    height: f32,
    vm: &ViewModel,
    x: f32,
    y: f32,
) -> Option<AssistantHit> {
    let sheet = compute_assistant_sheet_layout(width, 0.0, height, vm)?;
    let ui = &vm.dialog_assistant;
    if sheet.close.contains(x, y) {
        return Some(AssistantHit::Close);
    }
    if sheet.toggle_check.contains(x, y) || sheet.toggle_label.contains(x, y) {
        return Some(AssistantHit::ToggleEnabled);
    }
    if !ui.enabled {
        return None;
    }
    for (tab, rect) in &sheet.tabs {
        if rect.contains(x, y) {
            return Some(AssistantHit::Tab(*tab));
        }
    }
    match ui.tab {
        AssistantTab::Places => {
            if sheet.enumerate.contains(x, y) {
                if let Some(dialog) = &ui.attached {
                    return (dialog.kind == core_state::AssistantDialogKind::Open
                        && !ui.dialog_pending
                        && !ui.image_loading
                        && !ui.temp_creating)
                        .then_some(AssistantHit::QuickImage);
                }
                return Some(AssistantHit::EnumerateDialogs);
            }
            if ui.attached.is_some() && sheet.detach.contains(x, y) {
                return Some(AssistantHit::Detach);
            }
            for (index, rect) in &sheet.candidate_rows {
                if rect.contains(x, y) {
                    return Some(AssistantHit::DialogCandidate(*index));
                }
            }
            for (index, rect) in &sheet.place_rows {
                if rect.contains(x, y) {
                    if ui.attached.is_some() && x >= rect.right - 74.0 {
                        return Some(AssistantHit::JumpToPlace(*index));
                    }
                    return Some(AssistantHit::Place(*index));
                }
            }
            if sheet.load_place.contains(x, y) {
                return Some(AssistantHit::LoadPlace);
            }
            if sheet.navigate_place.contains(x, y) {
                return Some(AssistantHit::NavigateSelectedPlace);
            }
            if sheet.copy_place.contains(x, y) {
                return Some(AssistantHit::CopySelectedPlacePath);
            }
            if sheet.load_recent.contains(x, y) {
                return Some(AssistantHit::LoadRecent);
            }
            for (index, rect) in &sheet.browse_rows {
                if rect.contains(x, y) {
                    return Some(AssistantHit::BrowseFile(*index));
                }
            }
            if sheet.browse_prev.contains(x, y) {
                return Some(AssistantHit::BrowsePrev);
            }
            if sheet.browse_next.contains(x, y) {
                return Some(AssistantHit::BrowseNext);
            }
            if sheet.add_staged.contains(x, y) {
                return Some(AssistantHit::AddSelectedToStaging);
            }
        }
        AssistantTab::Staging => {
            for (index, rect) in &sheet.staging_rows {
                if rect.contains(x, y) {
                    return Some(AssistantHit::Staged(*index));
                }
            }
            if sheet.remove_staged.contains(x, y) {
                return Some(AssistantHit::RemoveStaged);
            }
            if sheet.clear_staged.contains(x, y) {
                return Some(AssistantHit::ClearStaged);
            }
            if sheet.recheck_staged.contains(x, y) {
                return Some(AssistantHit::RecheckStaged);
            }
            if sheet.drag_staged.contains(x, y) {
                return Some(AssistantHit::DragStaged);
            }
            if sheet.fill_staged.contains(x, y) {
                return Some(AssistantHit::FillSelectedStaged);
            }
        }
        AssistantTab::Image => {
            if sheet.paste_image.contains(x, y) {
                return Some(AssistantHit::PasteImage);
            }
            if sheet.generate_png.contains(x, y) {
                return Some(AssistantHit::GenerateTempPng);
            }
            if sheet.drag_temp.contains(x, y) {
                return Some(AssistantHit::DragTempPng);
            }
            if sheet.use_temp.contains(x, y) {
                return Some(AssistantHit::UseTempPng);
            }
            if sheet.discard_image.contains(x, y) {
                return Some(AssistantHit::DiscardImage);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_model::VfsPath;
    use core_state::{Action, AppState, AssistantAction};

    fn inside(bounds: RectF, rect: RectF) -> bool {
        rect.left >= bounds.left - 0.5
            && rect.right <= bounds.right + 0.5
            && rect.top >= bounds.top - 0.5
            && rect.bottom <= bounds.bottom + 0.5
    }

    fn state_view(tab: AssistantTab, enabled: bool) -> ViewModel {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("C:/Left"),
            VfsPath::from_raw("C:/Right"),
            None,
        );
        state.dispatch(Action::Assistant(AssistantAction::Open));
        if enabled {
            state.dispatch(Action::Assistant(AssistantAction::SetEnabled(true)));
        }
        state.dispatch(Action::Assistant(AssistantAction::SelectTab(tab)));
        state.view_model()
    }

    #[test]
    fn standalone_420_width_controls_stay_inside_the_sheet(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let vm = state_view(AssistantTab::Places, true);
        let sheet = compute_assistant_sheet_layout(420.0, 0.0, 700.0, &vm)
            .ok_or_else(|| std::io::Error::other("missing assistant layout"))?;
        for rect in [
            sheet.enumerate,
            sheet.dialog_info,
            sheet.detach,
            sheet.load_place,
            sheet.navigate_place,
            sheet.copy_place,
            sheet.load_recent,
            sheet.browse_header,
            sheet.browse_prev,
            sheet.browse_next,
            sheet.add_staged,
        ] {
            assert!(inside(sheet.bounds, rect), "out of bounds: {rect:?}");
        }
        assert!(sheet.load_place.right <= sheet.navigate_place.left + 0.5);
        assert!(sheet.navigate_place.right <= sheet.copy_place.left + 0.5);
        assert!(sheet.copy_place.right <= sheet.bounds.right + 0.5);
        assert!(sheet.add_staged.bottom <= sheet.body.bottom + 0.5);

        let vm = state_view(AssistantTab::Staging, true);
        let sheet = compute_assistant_sheet_layout(420.0, 0.0, 700.0, &vm)
            .ok_or_else(|| std::io::Error::other("missing assistant layout"))?;
        assert!(inside(sheet.bounds, sheet.drag_staged));
        assert!(inside(sheet.bounds, sheet.fill_staged));
        assert!(sheet.fill_staged.right <= sheet.bounds.right + 0.5);

        let vm = state_view(AssistantTab::Image, true);
        for height in [700.0, 640.0, 560.0, 500.0] {
            let sheet = compute_assistant_sheet_layout(420.0, 0.0, height, &vm)
                .ok_or_else(|| std::io::Error::other("missing assistant layout"))?;
            for rect in [
                sheet.paste_image,
                sheet.preview,
                sheet.generate_png,
                sheet.temp_info,
                sheet.drag_temp,
                sheet.use_temp,
                sheet.discard_image,
            ] {
                assert!(
                    inside(sheet.bounds, rect),
                    "out of bounds at {height}: {rect:?}"
                );
                assert!(rect.bottom <= sheet.body.bottom + 0.5 || rect == sheet.paste_image);
            }
        }
        Ok(())
    }

    #[test]
    fn full_pages_fit_at_minimum_and_compact_breakpoint() -> Result<(), Box<dyn std::error::Error>>
    {
        let mut vm = state_view(AssistantTab::Places, true);
        let ui = &mut vm.dialog_assistant;
        ui.places = ui.places.iter().cycle().take(4).cloned().collect();
        ui.candidates = vec![
            core_state::AssistantDialogInfo {
                window_id: 1,
                title: "Open".into(),
                process_name: "Example".into(),
                pid: 1,
                kind: core_state::AssistantDialogKind::Open
            };
            3
        ];
        ui.browse.files = vec![
            core_state::AssistantBrowseFile {
                path: "C:/a.txt".into(),
                name: "a.txt".into(),
                size: 1
            };
            4
        ];
        for height in [500.0, 560.0, 639.0, 640.0, 700.0] {
            let sheet =
                compute_assistant_sheet_layout(420.0, 0.0, height, &vm).ok_or("missing sheet")?;
            assert_eq!(sheet.browse_rows.len(), 4);
            assert!(sheet.copy_place.bottom < sheet.load_recent.top);
            assert!(sheet.browse_rows[3].1.bottom < sheet.add_staged.top);
            assert!(inside(sheet.body, sheet.add_staged));
            assert!(inside(sheet.body, sheet.browse_next));
            for (index, r) in sheet.browse_rows {
                let hit = assistant_window_hit_test(
                    420.0,
                    height,
                    &vm,
                    (r.left + r.right) / 2.0,
                    (r.top + r.bottom) / 2.0,
                );
                assert_eq!(hit, Some(AssistantHit::BrowseFile(index)));
            }
        }
        Ok(())
    }

    #[test]
    fn attached_shortcuts_do_not_override_selection_or_save_as(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let mut vm = state_view(AssistantTab::Places, true);
        for kind in [
            core_state::AssistantDialogKind::Open,
            core_state::AssistantDialogKind::SaveAs,
        ] {
            vm.dialog_assistant.attached = Some(core_state::AssistantDialogInfo {
                window_id: 1,
                title: "Example".into(),
                process_name: "Example".into(),
                pid: 5,
                kind,
            });
            for height in [500., 700.] {
                let sheet =
                    compute_assistant_sheet_layout(420., 0., height, &vm).ok_or("missing sheet")?;
                let hit = |x, y| assistant_window_hit_test(420., height, &vm, x, y);
                let r = sheet.enumerate;
                assert_eq!(
                    hit(r.left + 10., r.top + 10.),
                    (kind == core_state::AssistantDialogKind::Open)
                        .then_some(AssistantHit::QuickImage)
                );
                let (i, r) = sheet.place_rows.first().ok_or("missing row")?;
                assert_eq!(hit(r.left + 10., r.top + 6.), Some(AssistantHit::Place(*i)));
                assert_eq!(
                    hit(r.right - 20., r.top + 6.),
                    Some(AssistantHit::JumpToPlace(*i))
                );
            }
        }
        Ok(())
    }
}
