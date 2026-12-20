//! Pure DIP geometry and hit-testing implementing `DESIGN_SYSTEM.md` §1 chrome layout.

use core_model::{SortKey, VfsPath};
use core_state::{
    ContextMenuCommand, HistoryCompareSide, HistoryMergeChoice, HistoryMode, PaneId, PaneViewModel,
    SidebarSection, TabId, ViewMode, ViewModel,
};
use ui_tokens::{ChromeMetrics, Spacing};

use crate::assistant_layout::AssistantHit;
use crate::compare_layout::{compare_hit_test, CompareHit};
use crate::history_layout::history_hit_test;

pub const TAB_CHIP_WIDTH: f32 = 168.0;
pub const TAB_CLOSE_SIZE: f32 = 18.0;
pub const NEW_TAB_BTN_WIDTH: f32 = 28.0;
pub const TOOLBAR_BTN_SIZE: f32 = 28.0;
pub const TOOLBAR_BTN_GAP: f32 = 4.0;
pub const CRUMB_SEP_WIDTH: f32 = 14.0;
pub const SIDEBAR_ITEM_HEIGHT: f32 = 30.0;
pub const SIDEBAR_DRIVE_HEIGHT: f32 = 56.0;
pub const SIDEBAR_SECTION_HEIGHT: f32 = 26.0;
pub const CONTEXT_MENU_WIDTH: f32 = 248.0;
pub const CONTEXT_MENU_ITEM_HEIGHT: f32 = 30.0;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RectF {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl RectF {
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn width(self) -> f32 {
        (self.right - self.left).max(0.0)
    }

    pub fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }

    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn inset(self, dx: f32, dy: f32) -> Self {
        Self::new(
            (self.left + dx).min(self.right),
            (self.top + dy).min(self.bottom),
            (self.right - dx).max(self.left),
            (self.bottom - dy).max(self.top),
        )
    }
}

#[derive(Debug, Clone, Copy)]
pub struct TitlebarLayout {
    pub bounds: RectF,
    pub brand_rect: RectF,
    pub tab_strip: RectF,
    pub btn_minimize: RectF,
    pub btn_maximize: RectF,
    pub btn_close: RectF,
}

#[derive(Debug, Clone, Copy)]
pub struct ToolbarLayout {
    pub bounds: RectF,
    pub btn_sidebar: RectF,
    pub btn_back: RectF,
    pub btn_forward: RectF,
    pub btn_up: RectF,
    pub btn_refresh: RectF,
    pub address_bar: RectF,
    pub breadcrumb_area: RectF,
    pub search_box: RectF,
    pub search_clear: RectF,
    pub btn_history: RectF,
    pub btn_compare: RectF,
    pub btn_assistant: RectF,
    pub btn_view_mode: RectF,
    pub btn_split: RectF,
    pub btn_preview: RectF,
    pub btn_lang: RectF,
    pub btn_theme: RectF,
}

#[derive(Debug, Clone, Copy)]
pub struct StatusBarLayout {
    pub bounds: RectF,
    pub left_text: RectF,
    pub transfer_pill: RectF,
    pub right_space: RectF,
    pub btn_density: RectF,
}

#[derive(Debug, Clone, Copy)]
pub struct PaneLayout {
    pub pane: PaneId,
    pub bounds: RectF,
    pub pane_header: Option<RectF>,
    pub column_header: RectF,
    pub list_viewport: RectF,
    pub scrollbar_track: RectF,
    pub col_name_end: f32,
    pub col_modified_end: f32,
    pub col_type_end: f32,
    pub col_size_end: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct WindowLayout {
    pub width: f32,
    pub height: f32,
    pub titlebar: TitlebarLayout,
    pub toolbar: ToolbarLayout,
    pub sidebar: Option<RectF>,
    pub sidebar_splitter: Option<RectF>,
    pub canvas_frame: RectF,
    pub left_pane: PaneLayout,
    pub right_pane: Option<PaneLayout>,
    pub pane_divider: Option<RectF>,
    pub preview_pane: Option<RectF>,
    pub status_bar: StatusBarLayout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    WinMinimize,
    WinMaximize,
    WinClose,
    TitlebarDrag,
    TabChip {
        pane: PaneId,
        tab_id: TabId,
    },
    TabClose {
        pane: PaneId,
        tab_id: TabId,
    },
    NewTabButton {
        pane: PaneId,
    },
    ToggleSidebar,
    NavBack,
    NavForward,
    NavUp,
    NavRefreshOrStop,
    Breadcrumb {
        index: usize,
    },
    AddressBarEmpty,
    SearchBox,
    SearchClear,
    ToggleViewMode,
    ToggleHistory,
    ToggleCompare,
    ToggleAssistant,
    ToggleSplitPane,
    TogglePreviewPane,
    ToggleLanguage,
    ToggleTheme,
    SidebarItem {
        index: usize,
    },
    SidebarSplitter,
    SortHeader {
        pane: PaneId,
        key: SortKey,
    },
    FileRow {
        pane: PaneId,
        row: usize,
    },
    ScrollbarTrack {
        pane: PaneId,
    },
    PaneEmpty {
        pane: PaneId,
    },
    TransferPill,
    CycleDensity,
    ContextMenuItem {
        command: ContextMenuCommand,
    },
    PaletteHit {
        index: usize,
    },
    HistoryClose,
    HistoryCreatePoint,
    HistoryRequestGc,
    HistoryModeTab {
        mode: HistoryMode,
    },
    HistoryNote {
        snapshot_id: u64,
    },
    HistoryPreviewRow {
        index: usize,
    },
    HistoryPreviewParent,
    HistoryCompareWithCurrent,
    HistoryReturnNow,
    HistoryOpenGitActions,
    HistoryGitStageAll,
    HistoryGitUnstageAll,
    HistoryGraphZoomOut,
    HistoryGraphZoomIn,
    HistoryGraphFit,
    HistoryGraphFold,
    HistoryGraphLocateCurrent,
    HistoryTutorialOpen,
    HistoryTutorialAdvance,
    HistoryTutorialBack,
    HistoryTutorialReset,
    HistoryTutorialExit,
    HistoryRestore {
        target: u64,
    },
    HistoryTogglePin {
        snapshot_id: u64,
    },
    HistoryUndo {
        target: u64,
    },
    HistoryMerge {
        other: u64,
    },
    HistoryCompareStep {
        side: HistoryCompareSide,
        delta: i32,
    },
    HistoryCompareSwap,
    HistoryCancelDialog,
    HistoryConfirmRestore,
    HistorySaveAs,
    HistoryConfirmMerge {
        policy: HistoryMergeChoice,
    },
    HistoryConfirmGc,
    HistoryToggleGcForgetLinks,
    HistoryConfirmDialogAlt,
    HistoryRecoveryRetry,
    HistoryRecoveryAccept,
    HistoryRecoveryExport,
    Compare(CompareHit),
    Assistant(AssistantHit),
}

pub fn compute_window_layout(width: f32, height: f32, vm: &ViewModel) -> WindowLayout {
    let w = width.max(480.0);
    let h = height.max(320.0);

    // 1. Integrated Titlebar + Active Tab Strip (40px)
    let tb_h = ChromeMetrics::TITLEBAR_HEIGHT;
    let wbtn = ChromeMetrics::WINDOW_BTN_WIDTH;
    let btn_close = RectF::new(w - wbtn, 0.0, w, tb_h);
    let btn_maximize = RectF::new(w - wbtn * 2.0, 0.0, w - wbtn, tb_h);
    let btn_minimize = RectF::new(w - wbtn * 3.0, 0.0, w - wbtn * 2.0, tb_h);
    let brand_rect = RectF::new(Spacing::S12, 0.0, 108.0, tb_h);
    let tab_strip = RectF::new(
        brand_rect.right + Spacing::S8,
        0.0,
        btn_minimize.left - Spacing::S8,
        tb_h,
    );

    let titlebar = TitlebarLayout {
        bounds: RectF::new(0.0, 0.0, w, tb_h),
        brand_rect,
        tab_strip,
        btn_minimize,
        btn_maximize,
        btn_close,
    };

    // 2. Mandatory Navigation & Address Toolbar (40px)
    let nav_top = tb_h;
    let nav_bottom = nav_top + ChromeMetrics::TOOLBAR_HEIGHT;
    let cy_top = nav_top + (ChromeMetrics::TOOLBAR_HEIGHT - TOOLBAR_BTN_SIZE) * 0.5;
    let cy_bottom = cy_top + TOOLBAR_BTN_SIZE;

    let mut lx = Spacing::S8;
    let btn_sidebar = RectF::new(lx, cy_top, lx + TOOLBAR_BTN_SIZE, cy_bottom);
    lx += TOOLBAR_BTN_SIZE + Spacing::S8;
    let btn_back = RectF::new(lx, cy_top, lx + TOOLBAR_BTN_SIZE, cy_bottom);
    lx += TOOLBAR_BTN_SIZE + TOOLBAR_BTN_GAP;
    let btn_forward = RectF::new(lx, cy_top, lx + TOOLBAR_BTN_SIZE, cy_bottom);
    lx += TOOLBAR_BTN_SIZE + TOOLBAR_BTN_GAP;
    let btn_up = RectF::new(lx, cy_top, lx + TOOLBAR_BTN_SIZE, cy_bottom);
    lx += TOOLBAR_BTN_SIZE + TOOLBAR_BTN_GAP;
    let btn_refresh = RectF::new(lx, cy_top, lx + TOOLBAR_BTN_SIZE, cy_bottom);
    lx += TOOLBAR_BTN_SIZE + Spacing::S8;

    // Right action cluster (5 buttons: View, Split, Preview, Lang 中/EN, Theme) + instant filter box
    let mut rx = w - Spacing::S8;
    let btn_theme = RectF::new(rx - TOOLBAR_BTN_SIZE, cy_top, rx, cy_bottom);
    rx -= TOOLBAR_BTN_SIZE + TOOLBAR_BTN_GAP;
    let btn_lang = RectF::new(rx - TOOLBAR_BTN_SIZE, cy_top, rx, cy_bottom);
    rx -= TOOLBAR_BTN_SIZE + TOOLBAR_BTN_GAP;
    let btn_preview = RectF::new(rx - TOOLBAR_BTN_SIZE, cy_top, rx, cy_bottom);
    rx -= TOOLBAR_BTN_SIZE + TOOLBAR_BTN_GAP;
    let btn_split = RectF::new(rx - TOOLBAR_BTN_SIZE, cy_top, rx, cy_bottom);
    rx -= TOOLBAR_BTN_SIZE + TOOLBAR_BTN_GAP;
    let btn_view_mode = RectF::new(rx - TOOLBAR_BTN_SIZE, cy_top, rx, cy_bottom);
    rx -= TOOLBAR_BTN_SIZE + TOOLBAR_BTN_GAP;
    let btn_history = RectF::new(rx - TOOLBAR_BTN_SIZE, cy_top, rx, cy_bottom);
    rx -= TOOLBAR_BTN_SIZE + TOOLBAR_BTN_GAP;
    let compare_w = if w >= 900.0 { 108.0 } else { TOOLBAR_BTN_SIZE };
    let btn_compare = RectF::new(rx - compare_w, cy_top, rx, cy_bottom);
    rx -= compare_w + TOOLBAR_BTN_GAP;
    let assistant_w = if w >= 900.0 { 112.0 } else { TOOLBAR_BTN_SIZE };
    let btn_assistant = RectF::new(rx - assistant_w, cy_top, rx, cy_bottom);
    rx -= assistant_w + Spacing::S8;

    let search_w = if w >= 1000.0 { 232.0 } else { 172.0 };
    let search_box = RectF::new((rx - search_w).max(lx + 160.0), cy_top, rx, cy_bottom);
    let search_clear = RectF::new(
        search_box.right - 24.0,
        cy_top + 2.0,
        search_box.right - 4.0,
        cy_bottom - 2.0,
    );
    let address_bar = RectF::new(
        lx,
        cy_top,
        (search_box.left - Spacing::S8).max(lx + 80.0),
        cy_bottom,
    );
    let breadcrumb_area = RectF::new(
        address_bar.left + 28.0,
        address_bar.top + 2.0,
        (address_bar.right - 8.0).max(address_bar.left + 28.0),
        address_bar.bottom - 2.0,
    );

    let toolbar = ToolbarLayout {
        bounds: RectF::new(0.0, nav_top, w, nav_bottom),
        btn_sidebar,
        btn_back,
        btn_forward,
        btn_up,
        btn_refresh,
        address_bar,
        breadcrumb_area,
        search_box,
        search_clear,
        btn_history,
        btn_compare,
        btn_assistant,
        btn_view_mode,
        btn_split,
        btn_preview,
        btn_lang,
        btn_theme,
    };

    // 3. Status Bar (28px, NEVER omitted)
    let status_top = (h - ChromeMetrics::STATUS_BAR_HEIGHT).max(nav_bottom + 80.0);
    let btn_density = RectF::new(w - 92.0, status_top + 3.0, w - Spacing::S8, h - 3.0);
    let right_space = RectF::new(
        (btn_density.left - 140.0).max(w * 0.5),
        status_top,
        btn_density.left - Spacing::S8,
        h,
    );
    let pill_w = 280.0;
    let pill_left = ((w - pill_w) * 0.5).max(260.0);
    let transfer_pill = RectF::new(
        pill_left,
        status_top + 4.0,
        (pill_left + pill_w).min(right_space.left - 8.0),
        h - 4.0,
    );
    let left_text = RectF::new(
        Spacing::S12,
        status_top,
        transfer_pill.left - Spacing::S8,
        h,
    );

    let status_bar = StatusBarLayout {
        bounds: RectF::new(0.0, status_top, w, h),
        left_text,
        transfer_pill,
        right_space,
        btn_density,
    };

    // 4. Body: Sidebar + Main Canvas (1 or 2 panes) + Optional Preview Pane
    let body_top = nav_bottom;
    let body_bottom = status_top;

    let (sidebar, sidebar_splitter, content_left) = if vm.sidebar_visible {
        let sw = vm.sidebar_width.clamp(
            ChromeMetrics::SIDEBAR_MIN_WIDTH,
            ChromeMetrics::SIDEBAR_MAX_WIDTH.min(w * 0.35),
        );
        (
            Some(RectF::new(0.0, body_top, sw, body_bottom)),
            Some(RectF::new(sw - 2.0, body_top, sw + 2.0, body_bottom)),
            sw,
        )
    } else {
        (None, None, Spacing::S8)
    };

    let (preview_pane, content_right) = if vm.preview_pane_open && w >= 760.0 {
        let pw = ChromeMetrics::PREVIEW_PANE_WIDTH;
        (
            Some(RectF::new(
                w - pw,
                body_top,
                w - Spacing::S4,
                body_bottom - Spacing::S4,
            )),
            w - pw - Spacing::S4,
        )
    } else {
        (None, w - Spacing::S4)
    };

    let canvas_frame = RectF::new(
        content_left,
        body_top,
        content_right.max(content_left + 160.0),
        body_bottom - Spacing::S4,
    );
    let is_dual = vm.right.is_some();

    let (left_pane, right_pane, pane_divider) = if is_dual {
        let div_w = ChromeMetrics::DIVIDER_WIDTH;
        let half = ((canvas_frame.width() - div_w) * 0.5).max(160.0);
        let left_bounds = RectF::new(
            canvas_frame.left,
            canvas_frame.top,
            canvas_frame.left + half,
            canvas_frame.bottom,
        );
        let div = RectF::new(
            left_bounds.right,
            canvas_frame.top,
            left_bounds.right + div_w,
            canvas_frame.bottom,
        );
        let right_bounds = RectF::new(
            div.right,
            canvas_frame.top,
            canvas_frame.right.max(div.right + 120.0),
            canvas_frame.bottom,
        );
        (
            compute_pane_layout(PaneId::Left, left_bounds, true, vm.view_mode),
            Some(compute_pane_layout(
                PaneId::Right,
                right_bounds,
                true,
                vm.view_mode,
            )),
            Some(div),
        )
    } else {
        (
            compute_pane_layout(PaneId::Left, canvas_frame, false, vm.view_mode),
            None,
            None,
        )
    };

    WindowLayout {
        width: w,
        height: h,
        titlebar,
        toolbar,
        sidebar,
        sidebar_splitter,
        canvas_frame,
        left_pane,
        right_pane,
        pane_divider,
        preview_pane,
        status_bar,
    }
}

fn compute_pane_layout(
    pane: PaneId,
    bounds: RectF,
    show_pane_header: bool,
    view_mode: ViewMode,
) -> PaneLayout {
    let (pane_header, header_top) = if show_pane_header {
        let h_bottom = bounds.top + ChromeMetrics::PANE_TAB_HEIGHT;
        (
            Some(RectF::new(bounds.left, bounds.top, bounds.right, h_bottom)),
            h_bottom,
        )
    } else {
        (None, bounds.top)
    };

    let col_hdr_h = if view_mode == ViewMode::Details {
        ChromeMetrics::COLUMN_HEADER_HEIGHT
    } else {
        0.0
    };
    let column_header = RectF::new(
        bounds.left,
        header_top,
        bounds.right,
        header_top + col_hdr_h,
    );
    let sb_w = ChromeMetrics::SCROLLBAR_WIDTH;
    let list_viewport = RectF::new(
        bounds.left,
        column_header.bottom,
        (bounds.right - sb_w).max(bounds.left + 80.0),
        bounds.bottom,
    );
    let scrollbar_track = RectF::new(
        list_viewport.right,
        column_header.bottom,
        bounds.right,
        bounds.bottom,
    );

    let usable_w = list_viewport.width();
    let size_w = 88.0f32.min(usable_w * 0.18);
    let type_w = 72.0f32.min(usable_w * 0.14);
    let mod_w = if usable_w >= 460.0 { 134.0 } else { 0.0 };

    let col_size_end = list_viewport.right - Spacing::S8;
    let col_type_end = (col_size_end - size_w).max(list_viewport.left + 120.0);
    let col_modified_end = (col_type_end - type_w).max(list_viewport.left + 120.0);
    let col_name_end = (col_modified_end - mod_w).max(list_viewport.left + 120.0);

    PaneLayout {
        pane,
        bounds,
        pane_header,
        column_header,
        list_viewport,
        scrollbar_track,
        col_name_end,
        col_modified_end,
        col_type_end,
        col_size_end,
    }
}

/// Computes clickable tab chips + close buttons inside a tab strip (`titlebar` or `pane_header`).
#[derive(Debug, Clone, Copy)]
pub struct TabChipRects {
    pub tab_id: TabId,
    pub chip: RectF,
    pub close_btn: RectF,
}

pub fn compute_tab_rects(strip: RectF, pvm: &PaneViewModel) -> (Vec<TabChipRects>, RectF) {
    let tab_count = pvm.tabs.len().max(1) as f32;
    let avail = (strip.width() - NEW_TAB_BTN_WIDTH - Spacing::S12).max(80.0);
    let chip_w = (avail / tab_count - Spacing::S4).clamp(76.0, TAB_CHIP_WIDTH);

    let mut out = Vec::with_capacity(pvm.tabs.len());
    let mut x = strip.left + Spacing::S4;
    let top = strip.top + 6.0;
    let bottom = strip.bottom - 4.0;

    for tab in &pvm.tabs {
        let chip = RectF::new(
            x,
            top,
            (x + chip_w).min(strip.right - NEW_TAB_BTN_WIDTH - 4.0),
            bottom,
        );
        let cy = (chip.top + chip.bottom - TAB_CLOSE_SIZE) * 0.5;
        let close_btn = RectF::new(
            chip.right - TAB_CLOSE_SIZE - 4.0,
            cy,
            chip.right - 4.0,
            cy + TAB_CLOSE_SIZE,
        );
        out.push(TabChipRects {
            tab_id: tab.id,
            chip,
            close_btn,
        });
        x = chip.right + Spacing::S4;
    }

    let plus_top = strip.top + 8.0;
    let plus_bottom = strip.bottom - 6.0;
    let plus_rect = RectF::new(
        x,
        plus_top,
        (x + NEW_TAB_BTN_WIDTH).min(strip.right),
        plus_bottom,
    );
    (out, plus_rect)
}

/// Computes clickable `(breadcrumb_index, rect)` chips shared identically between renderer and hit-testing.
pub fn compute_breadcrumb_chips(
    area: RectF,
    breadcrumbs: &[(String, VfsPath)],
) -> Vec<(usize, RectF)> {
    if breadcrumbs.is_empty() || area.width() <= 24.0 {
        return Vec::new();
    }

    let widths: Vec<f32> = breadcrumbs
        .iter()
        .map(|(label, _)| estimate_chip_width(label))
        .collect();

    let mut start_idx = breadcrumbs.len();
    let mut used = 0.0f32;
    while start_idx > 0 {
        let next_idx = start_idx - 1;
        let extra = widths[next_idx]
            + if start_idx < breadcrumbs.len() {
                CRUMB_SEP_WIDTH
            } else {
                0.0
            };
        if used + extra <= area.width() || start_idx == breadcrumbs.len() {
            used += extra;
            start_idx = next_idx;
        } else {
            break;
        }
    }

    let mut out = Vec::with_capacity(breadcrumbs.len() - start_idx);
    let mut cursor_x = area.left;
    for (idx, &width) in widths.iter().enumerate().skip(start_idx) {
        let right = (cursor_x + width).min(area.right);
        out.push((idx, RectF::new(cursor_x, area.top, right, area.bottom)));
        cursor_x = right + CRUMB_SEP_WIDTH;
        if cursor_x >= area.right {
            break;
        }
    }
    out
}

fn estimate_chip_width(label: &str) -> f32 {
    let text_w: f32 = label
        .chars()
        .map(|c| if c.is_ascii() { 7.4 } else { 13.0 })
        .sum();
    (text_w + 14.0).clamp(28.0, 176.0)
}

/// Sidebar row layout item (section header or clickable entry).
#[derive(Debug, Clone, Copy)]
pub enum SidebarRowLayout {
    Header {
        section: SidebarSection,
        rect: RectF,
    },
    Entry {
        index: usize,
        rect: RectF,
    },
}

pub fn compute_sidebar_rows(sidebar: RectF, vm: &ViewModel) -> Vec<SidebarRowLayout> {
    let mut out = Vec::new();
    let mut y = sidebar.top + Spacing::S8;
    let mut current_section: Option<SidebarSection> = None;

    for (idx, entry) in vm.sidebar_entries.iter().enumerate() {
        if current_section != Some(entry.section) {
            if current_section.is_some() {
                y += Spacing::S8;
            }
            let hrect = RectF::new(
                sidebar.left + Spacing::S12,
                y,
                sidebar.right - Spacing::S8,
                y + SIDEBAR_SECTION_HEIGHT,
            );
            if hrect.top >= sidebar.bottom {
                break;
            }
            out.push(SidebarRowLayout::Header {
                section: entry.section,
                rect: hrect,
            });
            y = hrect.bottom;
            current_section = Some(entry.section);
        }

        let row_h = if entry.usage_ratio().is_some() {
            SIDEBAR_DRIVE_HEIGHT
        } else {
            SIDEBAR_ITEM_HEIGHT
        };
        let rect = RectF::new(
            sidebar.left + Spacing::S8,
            y,
            sidebar.right - Spacing::S8,
            y + row_h,
        );
        if rect.bottom > sidebar.bottom {
            break;
        }
        out.push(SidebarRowLayout::Entry { index: idx, rect });
        y = rect.bottom + Spacing::S2;
    }

    out
}

/// Computes total scrollable content height for a pane under the active `ViewMode` and `RowDensity`.
pub fn pane_content_height(pl: &PaneLayout, pvm: &PaneViewModel, vm: &ViewModel) -> f32 {
    match vm.view_mode {
        ViewMode::Details => pvm.visible_items as f32 * vm.density.row_height(),
        ViewMode::Grid | ViewMode::Gallery => {
            let cols = grid_columns(pl.list_viewport.width());
            let rows = pvm.visible_items.div_ceil(cols);
            rows as f32 * (ChromeMetrics::GRID_TILE_HEIGHT + ChromeMetrics::GRID_GAP)
                + ChromeMetrics::GRID_GAP
        }
    }
}

pub fn grid_columns(viewport_w: f32) -> usize {
    let step = ChromeMetrics::GRID_TILE_WIDTH + ChromeMetrics::GRID_GAP;
    (((viewport_w - ChromeMetrics::GRID_GAP) / step).floor() as usize).max(1)
}

/// Computes the vertical scrollbar thumb rectangle (if content overflows viewport).
pub fn compute_scrollbar_thumb(
    track: RectF,
    scroll_offset_px: f32,
    viewport_h: f32,
    content_h: f32,
) -> Option<RectF> {
    if content_h <= viewport_h + 1.0 || track.height() <= 24.0 {
        return None;
    }
    let ratio = (viewport_h / content_h).clamp(0.05, 1.0);
    let thumb_h = (track.height() * ratio).max(28.0).min(track.height());
    let max_scroll = (content_h - viewport_h).max(1.0);
    let frac = (scroll_offset_px / max_scroll).clamp(0.0, 1.0);
    let thumb_top = track.top + frac * (track.height() - thumb_h);
    Some(RectF::new(
        track.left + 2.0,
        thumb_top + 2.0,
        track.right - 2.0,
        (thumb_top + thumb_h - 2.0).max(thumb_top + 12.0),
    ))
}

/// Computes the floating flattened context menu bounding rect and per-item hit rects.
pub fn compute_context_menu_layout(
    window_w: f32,
    window_h: f32,
    vm: &ViewModel,
) -> Option<(RectF, Vec<(ContextMenuCommand, RectF)>)> {
    let menu = vm.context_menu.as_ref()?;
    let mut total_h = Spacing::S8;
    for item in &menu.items {
        if item.separator_before {
            total_h += 9.0;
        }
        total_h += CONTEXT_MENU_ITEM_HEIGHT;
    }
    total_h += Spacing::S4;

    let left = menu
        .x
        .min((window_w - CONTEXT_MENU_WIDTH - 8.0).max(8.0))
        .max(8.0);
    let top = menu.y.min((window_h - total_h - 8.0).max(8.0)).max(8.0);
    let box_rect = RectF::new(left, top, left + CONTEXT_MENU_WIDTH, top + total_h);

    let mut items_out = Vec::with_capacity(menu.items.len());
    let mut y = top + Spacing::S4;
    for item in &menu.items {
        if item.separator_before {
            y += 9.0;
        }
        let r = RectF::new(
            left + Spacing::S4,
            y,
            box_rect.right - Spacing::S4,
            y + CONTEXT_MENU_ITEM_HEIGHT,
        );
        items_out.push((item.command, r));
        y += CONTEXT_MENU_ITEM_HEIGHT;
    }

    Some((box_rect, items_out))
}

/// Layout for the centered `Ctrl+K` Global Instant Search Command Palette (`SRCH-01`).
#[derive(Debug, Clone)]
pub struct CommandPaletteLayout {
    pub card: RectF,
    pub input_row: RectF,
    pub badge_rect: RectF,
    pub rows: Vec<(usize, RectF)>,
}

pub fn compute_command_palette_layout(
    window_w: f32,
    window_h: f32,
    vm: &ViewModel,
) -> Option<CommandPaletteLayout> {
    let pal = vm.command_palette.as_ref()?;
    let card_w = 620.0f32.min(window_w - 48.0).max(320.0);
    let visible_rows = pal.results.len().min(8);
    let input_h = 44.0;
    let row_h = 44.0;
    let body_h = if visible_rows == 0 {
        44.0
    } else {
        visible_rows as f32 * row_h + Spacing::S8
    };
    let card_h = (input_h + body_h).min(window_h - 140.0);
    let left = (window_w - card_w) * 0.5;
    let top = 88.0;
    let card = RectF::new(left, top, left + card_w, top + card_h);
    let input_row = RectF::new(card.left, card.top, card.right, card.top + input_h);
    let badge_rect = RectF::new(
        card.right - 118.0,
        card.top + 11.0,
        card.right - 12.0,
        card.top + 33.0,
    );

    let mut rows = Vec::with_capacity(visible_rows);
    let mut y = input_row.bottom + Spacing::S4;
    for idx in 0..visible_rows {
        let r = RectF::new(
            card.left + Spacing::S4,
            y,
            card.right - Spacing::S4,
            y + row_h,
        );
        if r.bottom > card.bottom {
            break;
        }
        rows.push((idx, r));
        y += row_h;
    }

    Some(CommandPaletteLayout {
        card,
        input_row,
        badge_rect,
        rows,
    })
}

/// Deterministic hit-test across overlays, chrome, sidebar, panes, and status bar.
pub fn hit_test(layout: &WindowLayout, vm: &ViewModel, x: f32, y: f32) -> Option<HitTarget> {
    // 0a. Command Palette overlay intercepts hits first.
    if let Some(pal) = compute_command_palette_layout(layout.width, layout.height, vm) {
        if pal.card.contains(x, y) {
            for (index, rect) in pal.rows {
                if rect.contains(x, y) {
                    return Some(HitTarget::PaletteHit { index });
                }
            }
            return None;
        }
    }

    // 0b. Context menu overlay intercepts hits next.
    if let Some((menu_rect, items)) = compute_context_menu_layout(layout.width, layout.height, vm) {
        if menu_rect.contains(x, y) {
            for (cmd, rect) in items {
                if rect.contains(x, y) {
                    return Some(HitTarget::ContextMenuItem { command: cmd });
                }
            }
            return None;
        }
    }

    // 1. Titlebar
    if layout.titlebar.bounds.contains(x, y) {
        if layout.titlebar.btn_close.contains(x, y) {
            return Some(HitTarget::WinClose);
        }
        if layout.titlebar.btn_maximize.contains(x, y) {
            return Some(HitTarget::WinMaximize);
        }
        if layout.titlebar.btn_minimize.contains(x, y) {
            return Some(HitTarget::WinMinimize);
        }
        if layout.titlebar.tab_strip.contains(x, y) {
            let active_pvm = vm.active_pane_vm();
            let (tabs, plus_rect) = compute_tab_rects(layout.titlebar.tab_strip, active_pvm);
            for t in tabs {
                if t.chip.contains(x, y) {
                    if active_pvm.tabs.len() > 1 && t.close_btn.contains(x, y) {
                        return Some(HitTarget::TabClose {
                            pane: active_pvm.id,
                            tab_id: t.tab_id,
                        });
                    }
                    return Some(HitTarget::TabChip {
                        pane: active_pvm.id,
                        tab_id: t.tab_id,
                    });
                }
            }
            if plus_rect.contains(x, y) {
                return Some(HitTarget::NewTabButton {
                    pane: active_pvm.id,
                });
            }
        }
        return Some(HitTarget::TitlebarDrag);
    }

    // 2. Navigation & Address Toolbar
    if layout.toolbar.bounds.contains(x, y) {
        let tb = &layout.toolbar;
        if tb.btn_sidebar.contains(x, y) {
            return Some(HitTarget::ToggleSidebar);
        }
        if tb.btn_back.contains(x, y) {
            return Some(HitTarget::NavBack);
        }
        if tb.btn_forward.contains(x, y) {
            return Some(HitTarget::NavForward);
        }
        if tb.btn_up.contains(x, y) {
            return Some(HitTarget::NavUp);
        }
        if tb.btn_refresh.contains(x, y) {
            return Some(HitTarget::NavRefreshOrStop);
        }
        if tb.btn_view_mode.contains(x, y) {
            return Some(HitTarget::ToggleViewMode);
        }
        if tb.btn_history.contains(x, y) {
            return Some(HitTarget::ToggleHistory);
        }
        if tb.btn_compare.contains(x, y) {
            return Some(HitTarget::ToggleCompare);
        }
        if tb.btn_assistant.contains(x, y) {
            return Some(HitTarget::ToggleAssistant);
        }
        if tb.btn_split.contains(x, y) {
            return Some(HitTarget::ToggleSplitPane);
        }
        if tb.btn_preview.contains(x, y) {
            return Some(HitTarget::TogglePreviewPane);
        }
        if tb.btn_lang.contains(x, y) {
            return Some(HitTarget::ToggleLanguage);
        }
        if tb.btn_theme.contains(x, y) {
            return Some(HitTarget::ToggleTheme);
        }
        if tb.search_box.contains(x, y) {
            if !vm.active_pane_vm().filter_query.is_empty() && tb.search_clear.contains(x, y) {
                return Some(HitTarget::SearchClear);
            }
            return Some(HitTarget::SearchBox);
        }
        if tb.address_bar.contains(x, y) {
            if vm.address_edit.is_none() {
                let crumbs = &vm.active_pane_vm().breadcrumbs;
                for (index, rect) in compute_breadcrumb_chips(tb.breadcrumb_area, crumbs) {
                    if rect.contains(x, y) {
                        return Some(HitTarget::Breadcrumb { index });
                    }
                }
            }
            return Some(HitTarget::AddressBarEmpty);
        }
        return None;
    }

    // 2b. The File History sheet is modal over the file body while the titlebar and toolbar
    // stay available. Dialog clicks are resolved inside the history layout.
    if vm.history.is_some() {
        return history_hit_test(layout, vm, x, y);
    }
    if vm.compare.is_some() {
        return compare_hit_test(layout, vm, x, y);
    }

    // 3. Status Bar
    if layout.status_bar.bounds.contains(x, y) {
        if layout.status_bar.btn_density.contains(x, y) {
            return Some(HitTarget::CycleDensity);
        }
        if !vm.transfer_jobs.is_empty() && layout.status_bar.transfer_pill.contains(x, y) {
            return Some(HitTarget::TransferPill);
        }
        return None;
    }

    // 4. Sidebar & Splitter
    if let Some(split) = layout.sidebar_splitter {
        if split.contains(x, y) {
            return Some(HitTarget::SidebarSplitter);
        }
    }
    if let Some(sb) = layout.sidebar {
        if sb.contains(x, y) {
            for item in compute_sidebar_rows(sb, vm) {
                if let SidebarRowLayout::Entry { index, rect } = item {
                    if rect.contains(x, y) {
                        return Some(HitTarget::SidebarItem { index });
                    }
                }
            }
            return None;
        }
    }

    // 5. File Panes
    if layout.left_pane.bounds.contains(x, y) {
        return hit_test_pane(&layout.left_pane, &vm.left, vm, x, y);
    }
    if let (Some(rp), Some(rvm)) = (&layout.right_pane, &vm.right) {
        if rp.bounds.contains(x, y) {
            return hit_test_pane(rp, rvm, vm, x, y);
        }
    }

    None
}

fn hit_test_pane(
    pl: &PaneLayout,
    pvm: &PaneViewModel,
    vm: &ViewModel,
    x: f32,
    y: f32,
) -> Option<HitTarget> {
    if let Some(hdr) = pl.pane_header {
        if hdr.contains(x, y) {
            let (tabs, plus_rect) = compute_tab_rects(hdr, pvm);
            for t in tabs {
                if t.chip.contains(x, y) {
                    if pvm.tabs.len() > 1 && t.close_btn.contains(x, y) {
                        return Some(HitTarget::TabClose {
                            pane: pl.pane,
                            tab_id: t.tab_id,
                        });
                    }
                    return Some(HitTarget::TabChip {
                        pane: pl.pane,
                        tab_id: t.tab_id,
                    });
                }
            }
            if plus_rect.contains(x, y) {
                return Some(HitTarget::NewTabButton { pane: pl.pane });
            }
            return Some(HitTarget::PaneEmpty { pane: pl.pane });
        }
    }

    if pl.column_header.height() > 0.0 && pl.column_header.contains(x, y) {
        let key = if x < pl.col_name_end {
            SortKey::Name
        } else if x < pl.col_modified_end {
            SortKey::Modified
        } else if x < pl.col_type_end {
            SortKey::Extension
        } else {
            SortKey::Size
        };
        return Some(HitTarget::SortHeader { pane: pl.pane, key });
    }

    if pl.scrollbar_track.contains(x, y) {
        return Some(HitTarget::ScrollbarTrack { pane: pl.pane });
    }

    if pl.list_viewport.contains(x, y) {
        match vm.view_mode {
            ViewMode::Details => {
                let rel_y = (y - pl.list_viewport.top) + pvm.scroll_offset_px;
                if rel_y >= 0.0 {
                    let row = (rel_y / vm.density.row_height()) as usize;
                    if row < pvm.visible_items {
                        return Some(HitTarget::FileRow { pane: pl.pane, row });
                    }
                }
            }
            ViewMode::Grid | ViewMode::Gallery => {
                let cols = grid_columns(pl.list_viewport.width());
                let step_x = ChromeMetrics::GRID_TILE_WIDTH + ChromeMetrics::GRID_GAP;
                let step_y = ChromeMetrics::GRID_TILE_HEIGHT + ChromeMetrics::GRID_GAP;
                let rel_x = x - pl.list_viewport.left - ChromeMetrics::GRID_GAP;
                let rel_y =
                    (y - pl.list_viewport.top) + pvm.scroll_offset_px - ChromeMetrics::GRID_GAP;
                if rel_x >= 0.0 && rel_y >= 0.0 {
                    let col = (rel_x / step_x) as usize;
                    let row_idx = (rel_y / step_y) as usize;
                    let in_tile_x = (rel_x % step_x) < ChromeMetrics::GRID_TILE_WIDTH;
                    let in_tile_y = (rel_y % step_y) < ChromeMetrics::GRID_TILE_HEIGHT;
                    if col < cols && in_tile_x && in_tile_y {
                        let idx = row_idx * cols + col;
                        if idx < pvm.visible_items {
                            return Some(HitTarget::FileRow {
                                pane: pl.pane,
                                row: idx,
                            });
                        }
                    }
                }
            }
        }
        return Some(HitTarget::PaneEmpty { pane: pl.pane });
    }

    Some(HitTarget::PaneEmpty { pane: pl.pane })
}

pub fn pane_under_point(layout: &WindowLayout, x: f32, y: f32) -> Option<PaneId> {
    if layout.left_pane.bounds.contains(x, y) {
        return Some(PaneId::Left);
    }
    if let Some(rp) = &layout.right_pane {
        if rp.bounds.contains(x, y) {
            return Some(PaneId::Right);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_state::AppState;

    #[test]
    fn hit_tests_mandatory_chrome_buttons_and_snap_maximize() {
        let (state, _) = AppState::new(
            VfsPath::from_raw("C:/Users/Alice/Projects"),
            VfsPath::volumes_root(),
            None,
        );
        let vm = state.view_model();
        let layout = compute_window_layout(1360.0, 840.0, &vm);

        assert_eq!(
            hit_test(
                &layout,
                &vm,
                layout.titlebar.btn_maximize.left + 8.0,
                layout.titlebar.btn_maximize.top + 8.0
            ),
            Some(HitTarget::WinMaximize)
        );
        assert_eq!(
            hit_test(
                &layout,
                &vm,
                layout.toolbar.btn_back.left + 6.0,
                layout.toolbar.btn_back.top + 6.0
            ),
            Some(HitTarget::NavBack)
        );
        assert_eq!(
            hit_test(
                &layout,
                &vm,
                layout.toolbar.btn_forward.left + 6.0,
                layout.toolbar.btn_forward.top + 6.0
            ),
            Some(HitTarget::NavForward)
        );
        assert_eq!(
            hit_test(
                &layout,
                &vm,
                layout.toolbar.btn_up.left + 6.0,
                layout.toolbar.btn_up.top + 6.0
            ),
            Some(HitTarget::NavUp)
        );
        assert_eq!(
            hit_test(
                &layout,
                &vm,
                layout.toolbar.btn_refresh.left + 6.0,
                layout.toolbar.btn_refresh.top + 6.0
            ),
            Some(HitTarget::NavRefreshOrStop)
        );
        assert_eq!(
            hit_test(
                &layout,
                &vm,
                layout.toolbar.btn_lang.left + 6.0,
                layout.toolbar.btn_lang.top + 6.0
            ),
            Some(HitTarget::ToggleLanguage)
        );
        assert_eq!(
            hit_test(
                &layout,
                &vm,
                layout.status_bar.btn_density.left + 6.0,
                layout.status_bar.btn_density.top + 6.0
            ),
            Some(HitTarget::CycleDensity)
        );
    }

    #[test]
    fn compare_entry_and_sheet_controls_are_hittable() -> Result<(), Box<dyn std::error::Error>> {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("C:/Left"),
            VfsPath::from_raw("C:/Right"),
            None,
        );
        let vm = state.view_model();
        let layout = compute_window_layout(1360.0, 840.0, &vm);
        let compare = layout.toolbar.btn_compare;
        let x = (compare.left + compare.right) * 0.5;
        let y = (compare.top + compare.bottom) * 0.5;
        assert_eq!(hit_test(&layout, &vm, x, y), Some(HitTarget::ToggleCompare));

        state.dispatch(core_state::Action::Compare(core_state::CompareAction::Open));
        let vm = state.view_model();
        let layout = compute_window_layout(1360.0, 840.0, &vm);
        let sheet = crate::compare_layout::compute_compare_sheet_layout(
            1360.0,
            840.0,
            layout.toolbar.bounds.bottom,
            layout.status_bar.bounds.top,
            &vm,
        )
        .ok_or_else(|| std::io::Error::other("compare sheet layout was missing"))?;
        let center = |rect: RectF| {
            (
                (rect.left + rect.right) * 0.5,
                (rect.top + rect.bottom) * 0.5,
            )
        };
        let (x, y) = center(sheet.close);
        assert_eq!(
            hit_test(&layout, &vm, x, y),
            Some(HitTarget::Compare(CompareHit::Close))
        );
        let (x, y) = center(sheet.swap);
        assert_eq!(
            hit_test(&layout, &vm, x, y),
            Some(HitTarget::Compare(CompareHit::Swap))
        );
        let (x, y) = center(sheet.scan);
        assert_eq!(
            hit_test(&layout, &vm, x, y),
            Some(HitTarget::Compare(CompareHit::Scan))
        );
        let (x, y) = center(sheet.filter_toggle);
        assert_eq!(
            hit_test(&layout, &vm, x, y),
            Some(HitTarget::Compare(CompareHit::ToggleUnmatched))
        );
        let (category, rect) = &sheet.category_tabs[1];
        let (x, y) = center(*rect);
        assert_eq!(
            hit_test(&layout, &vm, x, y),
            Some(HitTarget::Compare(CompareHit::Category(*category)))
        );
        let (x, y) = center(sheet.plan_button);
        assert_eq!(
            hit_test(&layout, &vm, x, y),
            Some(HitTarget::Compare(CompareHit::PlanStart))
        );
        assert!(!sheet.rows.iter().any(|(_, rect)| rect.contains(x, y)));
        Ok(())
    }

    #[test]
    fn assistant_entry_settings_and_tab_controls_are_hittable(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("C:/Left"),
            VfsPath::from_raw("C:/Right"),
            None,
        );
        let vm = state.view_model();
        let layout = compute_window_layout(1360.0, 840.0, &vm);
        let button = layout.toolbar.btn_assistant;
        let (x, y) = (
            (button.left + button.right) * 0.5,
            (button.top + button.bottom) * 0.5,
        );
        assert_eq!(
            hit_test(&layout, &vm, x, y),
            Some(HitTarget::ToggleAssistant)
        );

        state.dispatch(core_state::Action::Assistant(
            core_state::AssistantAction::Open,
        ));
        let vm = state.view_model();
        let sheet = crate::assistant_layout::compute_assistant_sheet_layout(420.0, 0.0, 700.0, &vm)
            .ok_or_else(|| std::io::Error::other("assistant sheet layout was missing"))?;
        let center = |rect: RectF| {
            (
                (rect.left + rect.right) * 0.5,
                (rect.top + rect.bottom) * 0.5,
            )
        };
        let (x, y) = center(sheet.toggle_check);
        assert_eq!(
            crate::assistant_layout::assistant_window_hit_test(420.0, 700.0, &vm, x, y),
            Some(crate::assistant_layout::AssistantHit::ToggleEnabled)
        );
        state.dispatch(core_state::Action::Assistant(
            core_state::AssistantAction::SetEnabled(true),
        ));
        let vm = state.view_model();
        let sheet = crate::assistant_layout::compute_assistant_sheet_layout(420.0, 0.0, 700.0, &vm)
            .ok_or_else(|| std::io::Error::other("assistant sheet layout was missing"))?;
        let (tab, rect) = &sheet.tabs[1];
        let (x, y) = center(*rect);
        assert_eq!(
            crate::assistant_layout::assistant_window_hit_test(420.0, 700.0, &vm, x, y),
            Some(crate::assistant_layout::AssistantHit::Tab(*tab))
        );
        let (x, y) = center(sheet.enumerate);
        assert_eq!(
            crate::assistant_layout::assistant_window_hit_test(420.0, 700.0, &vm, x, y),
            Some(crate::assistant_layout::AssistantHit::EnumerateDialogs)
        );
        let (x, y) = center(sheet.load_recent);
        assert_eq!(
            crate::assistant_layout::assistant_window_hit_test(420.0, 700.0, &vm, x, y),
            Some(crate::assistant_layout::AssistantHit::LoadRecent)
        );
        // The main-window hit-test must not route to the assistant sheet anymore.
        let layout = compute_window_layout(1360.0, 840.0, &vm);
        assert_ne!(
            hit_test(&layout, &vm, x, y),
            Some(HitTarget::Assistant(
                crate::assistant_layout::AssistantHit::LoadRecent
            ))
        );
        Ok(())
    }

    #[test]
    fn compact_compare_layout_keeps_all_eight_page_rows_visible(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("C:/Left"),
            VfsPath::from_raw("C:/Right"),
            None,
        );
        state.dispatch(core_state::Action::Compare(core_state::CompareAction::Open));
        state.dispatch(core_state::Action::Compare(
            core_state::CompareAction::StartScan,
        ));
        let token = state
            .compare()
            .map(|ui| ui.scan_token)
            .ok_or_else(|| std::io::Error::other("no compare"))?;
        let rows = (0..10)
            .map(|index| core_state::CompareRowView {
                path: format!("/missing{index}"),
                category: core_state::CompareCategory::Missing,
                target: None,
                other_matches: Vec::new(),
                other_match_count: 0,
                unknown: None,
                same_identity: false,
            })
            .collect();
        state.dispatch(core_state::Action::Compare(
            core_state::CompareAction::ScanReady {
                token,
                result: core_state::CompareResultView {
                    rows,
                    counts: core_state::CompareCounts {
                        total: 10,
                        missing: 10,
                        ..Default::default()
                    },
                    shared_targets: Vec::new(),
                },
            },
        ));
        let vm = state.view_model();
        let layout = compute_window_layout(920.0, 560.0, &vm);
        let sheet = crate::compare_layout::compute_compare_sheet_layout(
            920.0,
            560.0,
            layout.toolbar.bounds.bottom,
            layout.status_bar.bounds.top,
            &vm,
        )
        .ok_or_else(|| std::io::Error::other("compare sheet layout was missing"))?;
        assert_eq!(sheet.rows.len(), 8);
        if let Some((_, row)) = sheet.rows.last() {
            assert!(row.bottom <= sheet.list.bottom + 0.5);
            assert!(row.height() >= 10.0);
        }
        Ok(())
    }

    #[test]
    fn compact_assistant_layout_keeps_actions_inside_body() -> Result<(), Box<dyn std::error::Error>>
    {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("C:/Left"),
            VfsPath::from_raw("C:/Right"),
            None,
        );
        state.dispatch(core_state::Action::Assistant(
            core_state::AssistantAction::Open,
        ));
        state.dispatch(core_state::Action::Assistant(
            core_state::AssistantAction::SetEnabled(true),
        ));
        let vm = state.view_model();
        let layout = compute_window_layout(920.0, 560.0, &vm);
        let sheet = crate::assistant_layout::compute_assistant_sheet_layout(
            920.0,
            layout.toolbar.bounds.bottom,
            layout.status_bar.bounds.top,
            &vm,
        )
        .ok_or_else(|| std::io::Error::other("assistant sheet layout was missing"))?;
        assert!(sheet.enumerate.bottom <= sheet.body.bottom + 0.5);
        assert!(sheet.add_staged.bottom <= sheet.body.bottom + 0.5);
        assert!(sheet.load_recent.bottom <= sheet.body.bottom + 0.5);
        Ok(())
    }
}
