//! Shared Direct2D + DirectWrite scene painter implementing `DESIGN_SYSTEM.md`.
//!
//! Consumed identically by:
//! - `app-win` (live Win32 window with Windows 11 Mica Alt backdrop + DXGI Flip-Discard SwapChain)
//! - `ui-gallery` (offscreen WIC PNG visual verification gate)
//!
//! Hard invariants:
//! - ZERO hardcoded hex colors — every brush derives strictly from `ui_tokens::ThemeTokens`.
//! - Grayscale DirectWrite antialiasing (`D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE`) to avoid RGB fringing on Mica.
//! - OpenType Tabular Figures (`DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES`) on all numeric columns.

#![cfg(windows)]

use core_model::{CloudStatus, SortDirection, SortKey, VfsScheme};
use core_state::{
    AssistantDialogKind, AssistantTab, CompareCategory, ComparePhase, ComparePlanConflictKind,
    FocusTarget, HistoryCompareSide, HistoryDiffKind, HistoryUiState, InlineRenameState, PaneId,
    PaneViewModel, SidebarSection, ToastLevel, ToastMessage, ViewMode, ViewModel,
    COMPARE_PLAN_PAGE_SIZE,
};
use thiserror::Error;
use ui_tokens::{ChromeMetrics, Radii, Rgba, RowDensity, Spacing, ThemeMode, ThemeTokens};
use windows::core::HSTRING;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ANTIALIAS_MODE_ALIASED,
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ROUNDED_RECT, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, IDWriteTypography,
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_RANGE, DWRITE_WORD_WRAPPING_NO_WRAP,
    DWRITE_WORD_WRAPPING_WRAP,
};

use crate::assistant_layout::{compute_assistant_sheet_layout, AssistantHit};
use crate::compare_layout::{compute_compare_sheet_layout, CompareHit};
use crate::history_layout::{
    compute_history_sheet_layout, HistoryCompareLayout, HistoryDialogKind, HistoryDialogLayout,
    HistoryGraphLayout, HistoryPreviewLayout, HistorySheetLayout, HistoryTimelineLayout,
};
use crate::i18n::{self, UiLang};
use crate::icons;
use crate::layout::{
    compute_breadcrumb_chips, compute_command_palette_layout, compute_context_menu_layout,
    compute_scrollbar_thumb, compute_sidebar_rows, compute_tab_rects, compute_window_layout,
    grid_columns, pane_content_height, HitTarget, PaneLayout, RectF, SidebarRowLayout,
    WindowLayout, CRUMB_SEP_WIDTH,
};

#[derive(Debug, Error)]
pub enum PaintError {
    #[error("Win32 Direct2D/DirectWrite error: {0}")]
    Win32(#[from] windows::core::Error),
}

struct ThemeBrushes {
    mode: ThemeMode,
    surface_backdrop: ID2D1SolidColorBrush,
    surface_canvas: ID2D1SolidColorBrush,
    surface_input: ID2D1SolidColorBrush,
    surface_elevated: ID2D1SolidColorBrush,
    surface_hover: ID2D1SolidColorBrush,
    surface_selected: ID2D1SolidColorBrush,
    surface_selected_unfocused: ID2D1SolidColorBrush,
    border_subtle: ID2D1SolidColorBrush,
    border_strong: ID2D1SolidColorBrush,
    text_primary: ID2D1SolidColorBrush,
    text_primary_cut: ID2D1SolidColorBrush,
    text_secondary: ID2D1SolidColorBrush,
    text_muted: ID2D1SolidColorBrush,
    accent_primary: ID2D1SolidColorBrush,
    accent_subtle: ID2D1SolidColorBrush,
    status_success: ID2D1SolidColorBrush,
    status_warning: ID2D1SolidColorBrush,
    status_danger: ID2D1SolidColorBrush,
    icon_folder_fill: ID2D1SolidColorBrush,
    icon_folder_stroke: ID2D1SolidColorBrush,
    icon_code: ID2D1SolidColorBrush,
    icon_media: ID2D1SolidColorBrush,
    icon_archive: ID2D1SolidColorBrush,
    icon_pdf: ID2D1SolidColorBrush,
    icon_drive: ID2D1SolidColorBrush,
    shadow_overlay: ID2D1SolidColorBrush,
    text_on_accent: ID2D1SolidColorBrush,
}

impl ThemeBrushes {
    fn from_tokens(ctx: &ID2D1DeviceContext, tokens: ThemeTokens) -> Result<Self, PaintError> {
        let c = tokens.colors;
        Ok(Self {
            mode: tokens.mode,
            surface_backdrop: brush(ctx, c.surface_backdrop)?,
            surface_canvas: brush(ctx, c.surface_canvas)?,
            surface_input: brush(ctx, c.surface_input)?,
            surface_elevated: brush(ctx, c.surface_elevated)?,
            surface_hover: brush(ctx, c.surface_hover)?,
            surface_selected: brush(ctx, c.surface_selected)?,
            surface_selected_unfocused: brush(ctx, c.surface_selected_unfocused)?,
            border_subtle: brush(ctx, c.border_subtle)?,
            border_strong: brush(ctx, c.border_strong)?,
            text_primary: brush(ctx, c.text_primary)?,
            text_primary_cut: brush(ctx, c.text_primary.with_alpha(0.5))?,
            text_secondary: brush(ctx, c.text_secondary)?,
            text_muted: brush(ctx, c.text_muted)?,
            accent_primary: brush(ctx, c.accent_primary)?,
            accent_subtle: brush(ctx, c.accent_primary.with_alpha(0.18))?,
            status_success: brush(ctx, c.status_success)?,
            status_warning: brush(ctx, c.status_warning)?,
            status_danger: brush(ctx, c.status_danger)?,
            icon_folder_fill: brush(ctx, c.icon_folder.with_alpha(0.28))?,
            icon_folder_stroke: brush(ctx, c.icon_folder)?,
            icon_code: brush(ctx, c.icon_code)?,
            icon_media: brush(ctx, c.icon_media)?,
            icon_archive: brush(ctx, c.icon_archive)?,
            icon_pdf: brush(ctx, c.icon_pdf)?,
            icon_drive: brush(ctx, c.icon_drive)?,
            shadow_overlay: brush(ctx, c.shadow_overlay)?,
            text_on_accent: brush(ctx, c.text_on_accent)?,
        })
    }
}

/// Stateless-per-frame Direct2D/DirectWrite painter driven purely by `ThemeTokens` & `ViewModel`.
pub struct ScenePainter {
    dwrite: IDWriteFactory,
    typography_tnum: IDWriteTypography,
    fmt_ui: IDWriteTextFormat,
    fmt_ui_sm: IDWriteTextFormat,
    fmt_wrap_sm: IDWriteTextFormat,
    fmt_ui_lg: IDWriteTextFormat,
    fmt_ui_title: IDWriteTextFormat,
    fmt_ui_bold: IDWriteTextFormat,
    fmt_ui_section: IDWriteTextFormat,
    fmt_ui_center: IDWriteTextFormat,
    fmt_row_compact: IDWriteTextFormat,
    fmt_row_default: IDWriteTextFormat,
    fmt_row_comfortable: IDWriteTextFormat,
    fmt_tnum_right: IDWriteTextFormat,
    fmt_tnum_left: IDWriteTextFormat,
    fmt_code: IDWriteTextFormat,
    brushes: Option<ThemeBrushes>,
    lang: UiLang,
}

impl std::fmt::Debug for ScenePainter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScenePainter").finish_non_exhaustive()
    }
}

impl ScenePainter {
    pub fn new() -> Result<Self, PaintError> {
        // SAFETY: Creates a shared DirectWrite factory on the rendering thread.
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }?;
        // SAFETY: Configures OpenType `tnum` (tabular numerals) for aligned Size/Date/Count columns.
        let typography_tnum = unsafe { dwrite.CreateTypography() }?;
        unsafe {
            typography_tnum.AddFontFeature(DWRITE_FONT_FEATURE {
                nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                parameter: 1,
            })?;
        }

        // Windows 10 and minimal installations may lack the variable family.
        // DirectWrite can accept a missing family and then paint no glyphs.
        let mut collection = None;
        // SAFETY: DirectWrite fills an owned COM reference in this local slot.
        let _ = unsafe { dwrite.GetSystemFontCollection(&mut collection, false) };
        let installed = |family: &str| {
            let mut index = 0u32;
            let mut exists = windows::Win32::Foundation::BOOL::default();
            collection.as_ref().is_some_and(|fonts| {
                // SAFETY: the family name and both output pointers live through the query.
                unsafe { fonts.FindFamilyName(&HSTRING::from(family), &mut index, &mut exists) }
                    .is_ok()
                    && exists.as_bool()
            })
        };
        let ui_font = [
            "Segoe UI Variable Text",
            "Segoe UI",
            "Microsoft YaHei",
            "PingFang SC",
            "Hiragino Sans GB",
            "Heiti SC",
            "Noto Sans CJK SC",
            "Tahoma",
            "Arial",
        ]
        .into_iter()
        .find(|f| installed(f))
        .unwrap_or("Segoe UI");
        let mono_font = if installed("Consolas") {
            "Consolas"
        } else {
            ui_font
        };
        let fmt_ui = make_fmt(
            &dwrite,
            ui_font,
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let fmt_ui_sm = make_fmt(
            &dwrite,
            ui_font,
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let fmt_wrap_sm = make_wrap_fmt(
            &dwrite,
            ui_font,
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let fmt_ui_lg = make_fmt(
            &dwrite,
            ui_font,
            15.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let fmt_ui_title = make_fmt(
            &dwrite,
            ui_font,
            21.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let fmt_ui_bold = make_fmt(
            &dwrite,
            ui_font,
            12.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let fmt_ui_section = make_fmt(
            &dwrite,
            ui_font,
            11.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let fmt_ui_center = make_fmt(
            &dwrite,
            ui_font,
            12.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_TEXT_ALIGNMENT_CENTER,
        )?;

        let fmt_row_compact = make_fmt(
            &dwrite,
            ui_font,
            RowDensity::Compact.font_size(),
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let fmt_row_default = make_fmt(
            &dwrite,
            ui_font,
            RowDensity::Default.font_size(),
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let fmt_row_comfortable = make_fmt(
            &dwrite,
            ui_font,
            RowDensity::Comfortable.font_size(),
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;

        let fmt_tnum_right = make_fmt(
            &dwrite,
            ui_font,
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_TRAILING,
        )?;
        let fmt_tnum_left = make_fmt(
            &dwrite,
            ui_font,
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;
        let fmt_code = make_fmt(
            &dwrite,
            mono_font,
            11.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;

        Ok(Self {
            dwrite,
            typography_tnum,
            fmt_ui,
            fmt_ui_sm,
            fmt_wrap_sm,
            fmt_ui_lg,
            fmt_ui_title,
            fmt_ui_bold,
            fmt_ui_section,
            fmt_ui_center,
            fmt_row_compact,
            fmt_row_default,
            fmt_row_comfortable,
            fmt_tnum_right,
            fmt_tnum_left,
            fmt_code,
            brushes: None,
            lang: UiLang::En,
        })
    }

    /// Sets the active UI language (`UiLang::Zh` or `UiLang::En`) for immediate live redraw.
    pub fn set_lang(&mut self, lang: UiLang) {
        self.lang = lang;
    }

    fn ensure_brushes(
        &mut self,
        ctx: &ID2D1DeviceContext,
        mode: ThemeMode,
    ) -> Result<(), PaintError> {
        let needs_rebuild = !matches!(&self.brushes, Some(b) if b.mode == mode);
        if needs_rebuild {
            self.brushes = Some(ThemeBrushes::from_tokens(ctx, ThemeTokens::for_mode(mode))?);
        }
        Ok(())
    }

    /// Paints the complete FolioTrail window onto `ctx` (caller handles `BeginDraw`/`EndDraw`).
    pub fn paint_scene(
        &mut self,
        ctx: &ID2D1DeviceContext,
        width_dip: f32,
        height_dip: f32,
        vm: &ViewModel,
        hover: Option<HitTarget>,
        backdrop_transparent: bool,
    ) -> Result<WindowLayout, PaintError> {
        self.ensure_brushes(ctx, vm.theme)?;
        let Some(b) = &self.brushes else {
            return Ok(compute_window_layout(width_dip, height_dip, vm));
        };

        // Grayscale DirectWrite antialiasing on Mica/alpha layers (DESIGN_SYSTEM.md §4).
        // SAFETY: Called inside an active Direct2D draw frame.
        unsafe {
            ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            if backdrop_transparent {
                ctx.Clear(Some(&D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                }));
            } else {
                let c = ThemeTokens::for_mode(vm.theme).colors.surface_backdrop;
                ctx.Clear(Some(&to_d2d_color(c)));
            }
        }

        let layout = compute_window_layout(width_dip, height_dip, vm);

        self.draw_titlebar(ctx, b, &layout, vm, hover);
        self.draw_toolbar(ctx, b, &layout, vm, hover);

        if vm.compare.is_some() {
            self.draw_compare_sheet(ctx, b, &layout, vm, hover);
            self.draw_status_bar(ctx, b, &layout, vm, hover);
            if let Some(toast) = &vm.toast {
                self.draw_toast_capsule(ctx, b, &layout, toast, false);
            }
            return Ok(layout);
        }

        if vm.history.is_some() {
            self.draw_history_sheet(ctx, b, &layout, vm, hover);
            self.draw_status_bar(ctx, b, &layout, vm, hover);
            if let Some(toast) = &vm.toast {
                self.draw_toast_capsule(ctx, b, &layout, toast, false);
            }
            return Ok(layout);
        }

        if let Some(sb) = layout.sidebar {
            self.draw_sidebar(ctx, b, sb, vm, hover);
        }

        // Inset rounded canvas card meeting sidebar & toolbar (DESIGN_SYSTEM.md §2.2).
        fill_rr(ctx, layout.canvas_frame, Radii::MD, &b.surface_canvas);
        stroke_rr(ctx, layout.canvas_frame, Radii::MD, &b.border_subtle, 1.0);

        self.draw_pane(ctx, b, &layout.left_pane, &vm.left, vm, hover);
        if let (Some(rp), Some(rvm)) = (&layout.right_pane, &vm.right) {
            self.draw_pane(ctx, b, rp, rvm, vm, hover);
        }
        if let Some(div) = layout.pane_divider {
            let cx = (div.left + div.right) * 0.5;
            draw_vline(ctx, cx, div.top + 4.0, div.bottom - 4.0, &b.border_subtle);
        }

        if let Some(preview_rect) = layout.preview_pane {
            self.draw_preview_pane(ctx, b, preview_rect, vm);
        }

        self.draw_status_bar(ctx, b, &layout, vm, hover);

        // Floating overlays (Transfer Queue Drawer, Toast Capsule & Flattened Context Menu)
        if vm.transfer_drawer_open && !vm.transfer_jobs.is_empty() {
            self.draw_transfer_drawer(ctx, b, &layout, vm);
        }
        if let Some(toast) = &vm.toast {
            self.draw_toast_capsule(ctx, b, &layout, toast, vm.transfer_drawer_open);
        }
        if vm.context_menu.is_some() {
            self.draw_context_menu(ctx, b, &layout, vm, hover);
        }
        if vm.command_palette.is_some() {
            self.draw_command_palette(ctx, b, &layout, vm, hover);
        }

        Ok(layout)
    }

    fn draw_titlebar(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        layout: &WindowLayout,
        vm: &ViewModel,
        hover: Option<HitTarget>,
    ) {
        let tb = &layout.titlebar;
        // Brand pill
        let icon_rect = RectF::new(tb.brand_rect.left, 11.0, tb.brand_rect.left + 18.0, 29.0);
        icons::draw_folder_icon(ctx, icon_rect, &b.icon_folder_fill, &b.accent_primary);
        self.draw_text(
            ctx,
            "FolioTrail",
            &self.fmt_ui_bold,
            RectF::new(
                icon_rect.right + 6.0,
                tb.bounds.top,
                tb.brand_rect.right,
                tb.bounds.bottom,
            ),
            &b.text_primary,
        );

        // Active pane tabs integrated into titlebar
        let active_pvm = vm.active_pane_vm();
        let (tabs, plus_rect) = compute_tab_rects(tb.tab_strip, active_pvm);
        for (idx, tr) in tabs.iter().enumerate() {
            let Some(tab) = active_pvm.tabs.get(idx) else {
                continue;
            };
            let is_hover = hover
                == Some(HitTarget::TabChip {
                    pane: active_pvm.id,
                    tab_id: tab.id,
                })
                || hover
                    == Some(HitTarget::TabClose {
                        pane: active_pvm.id,
                        tab_id: tab.id,
                    });
            if tab.active {
                fill_rr(ctx, tr.chip, Radii::SM, &b.surface_canvas);
                stroke_rr(ctx, tr.chip, Radii::SM, &b.border_strong, 1.0);
                let accent_bar = RectF::new(
                    tr.chip.left + 8.0,
                    tr.chip.top,
                    tr.chip.right - 8.0,
                    tr.chip.top + 2.0,
                );
                fill_rect(ctx, accent_bar, &b.accent_primary);
            } else if is_hover {
                fill_rr(ctx, tr.chip, Radii::SM, &b.surface_hover);
            }

            let tab_icon = RectF::new(
                tr.chip.left + 8.0,
                tr.chip.top + 7.0,
                tr.chip.left + 22.0,
                tr.chip.bottom - 7.0,
            );
            icons::draw_folder_icon(ctx, tab_icon, &b.icon_folder_fill, &b.icon_folder_stroke);

            let title_right = if active_pvm.tabs.len() > 1 {
                tr.close_btn.left - 2.0
            } else {
                tr.chip.right - 8.0
            };
            let title_base = i18n::tab_or_crumb_label(self.lang, &tab.title);
            let title = if tab.loading {
                format!("{title_base}...")
            } else {
                title_base.to_owned()
            };
            self.draw_text(
                ctx,
                &title,
                if tab.active {
                    &self.fmt_ui_bold
                } else {
                    &self.fmt_ui
                },
                RectF::new(
                    tab_icon.right + 6.0,
                    tr.chip.top,
                    title_right,
                    tr.chip.bottom,
                ),
                if tab.active {
                    &b.text_primary
                } else {
                    &b.text_secondary
                },
            );

            if active_pvm.tabs.len() > 1 && (tab.active || is_hover) {
                if hover
                    == Some(HitTarget::TabClose {
                        pane: active_pvm.id,
                        tab_id: tab.id,
                    })
                {
                    fill_rr(ctx, tr.close_btn, Radii::XS, &b.surface_hover);
                }
                icons::draw_close_x(ctx, tr.close_btn, &b.text_secondary, 3.2);
            }
        }

        if hover
            == Some(HitTarget::NewTabButton {
                pane: active_pvm.id,
            })
        {
            fill_rr(ctx, plus_rect, Radii::SM, &b.surface_hover);
        }
        icons::draw_plus(ctx, plus_rect, &b.text_secondary);

        // Native-style Windows 11 Caption Controls (Minimize / Maximize [Snap Layouts] / Close)
        if hover == Some(HitTarget::WinMinimize) {
            fill_rect(ctx, tb.btn_minimize, &b.surface_hover);
        }
        icons::draw_minimize(ctx, tb.btn_minimize, &b.text_primary);

        if hover == Some(HitTarget::WinMaximize) {
            fill_rect(ctx, tb.btn_maximize, &b.surface_hover);
        }
        icons::draw_maximize(ctx, tb.btn_maximize, &b.text_primary);

        let close_hover = hover == Some(HitTarget::WinClose);
        if close_hover {
            fill_rect(ctx, tb.btn_close, &b.status_danger);
        }
        icons::draw_close_x(
            ctx,
            tb.btn_close,
            if close_hover {
                &b.text_on_accent
            } else {
                &b.text_primary
            },
            4.5,
        );
    }

    fn draw_toolbar(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        layout: &WindowLayout,
        vm: &ViewModel,
        hover: Option<HitTarget>,
    ) {
        let tb = &layout.toolbar;
        let active_pvm = vm.active_pane_vm();

        // Left: Sidebar toggle + mandatory Back / Forward / Up / Refresh(or Stop)
        self.draw_icon_btn_bg(
            ctx,
            b,
            tb.btn_sidebar,
            hover == Some(HitTarget::ToggleSidebar),
            vm.sidebar_visible,
        );
        icons::draw_sidebar_toggle(
            ctx,
            tb.btn_sidebar,
            if vm.sidebar_visible {
                &b.accent_primary
            } else {
                &b.text_secondary
            },
        );

        let can_back = active_pvm.can_go_back;
        self.draw_icon_btn_bg(
            ctx,
            b,
            tb.btn_back,
            can_back && hover == Some(HitTarget::NavBack),
            false,
        );
        icons::draw_arrow_left(
            ctx,
            tb.btn_back,
            if can_back {
                &b.text_primary
            } else {
                &b.text_muted
            },
        );

        let can_fwd = active_pvm.can_go_forward;
        self.draw_icon_btn_bg(
            ctx,
            b,
            tb.btn_forward,
            can_fwd && hover == Some(HitTarget::NavForward),
            false,
        );
        icons::draw_arrow_right(
            ctx,
            tb.btn_forward,
            if can_fwd {
                &b.text_primary
            } else {
                &b.text_muted
            },
        );

        let can_up = !active_pvm.path.is_virtual();
        self.draw_icon_btn_bg(
            ctx,
            b,
            tb.btn_up,
            can_up && hover == Some(HitTarget::NavUp),
            false,
        );
        icons::draw_arrow_up(
            ctx,
            tb.btn_up,
            if can_up {
                &b.text_primary
            } else {
                &b.text_muted
            },
        );

        self.draw_icon_btn_bg(
            ctx,
            b,
            tb.btn_refresh,
            hover == Some(HitTarget::NavRefreshOrStop),
            false,
        );
        if active_pvm.loading {
            icons::draw_close_x(ctx, tb.btn_refresh, &b.status_warning, 4.5);
        } else {
            icons::draw_refresh(ctx, tb.btn_refresh, &b.text_primary);
        }

        // Center: Interactive Breadcrumb & Editable Path Bar
        let addr_focused = matches!(vm.focus, FocusTarget::AddressBar(_));
        fill_rr(ctx, tb.address_bar, Radii::SM, &b.surface_input);
        stroke_rr(
            ctx,
            tb.address_bar,
            Radii::SM,
            if addr_focused {
                &b.accent_primary
            } else {
                &b.border_subtle
            },
            1.0,
        );

        let ns_rect = RectF::new(
            tb.address_bar.left + 6.0,
            tb.address_bar.top + 6.0,
            tb.address_bar.left + 22.0,
            tb.address_bar.bottom - 6.0,
        );
        match active_pvm.path.scheme() {
            VfsScheme::Wsl | VfsScheme::Unc | VfsScheme::Network => {
                icons::draw_sidebar_icon(
                    ctx,
                    ns_rect,
                    core_state::SidebarIcon::Network,
                    &b.icon_folder_fill,
                    &b.icon_folder_stroke,
                    &b.text_secondary,
                    &b.accent_primary,
                );
            }
            VfsScheme::Virtual => {
                icons::draw_drive_icon(ctx, ns_rect, &b.text_secondary, &b.accent_primary);
            }
            _ => {
                icons::draw_folder_icon(ctx, ns_rect, &b.icon_folder_fill, &b.icon_folder_stroke);
            }
        }

        if let Some(edit) = &vm.address_edit {
            let text_with_caret = format!("{}|", edit.text);
            self.draw_text(
                ctx,
                &text_with_caret,
                &self.fmt_ui,
                tb.breadcrumb_area,
                &b.text_primary,
            );
        } else {
            let chips = compute_breadcrumb_chips(tb.breadcrumb_area, &active_pvm.breadcrumbs);
            for (pos, (crumb_idx, chip_rect)) in chips.iter().enumerate() {
                let is_last = *crumb_idx + 1 == active_pvm.breadcrumbs.len();
                let is_hover = hover == Some(HitTarget::Breadcrumb { index: *crumb_idx });
                if is_hover {
                    fill_rr(ctx, *chip_rect, Radii::XS, &b.surface_hover);
                }
                if let Some((label, _)) = active_pvm.breadcrumbs.get(*crumb_idx) {
                    let tr = RectF::new(
                        chip_rect.left + 6.0,
                        chip_rect.top,
                        chip_rect.right - 6.0,
                        chip_rect.bottom,
                    );
                    self.draw_text(
                        ctx,
                        i18n::tab_or_crumb_label(self.lang, label),
                        if is_last {
                            &self.fmt_ui_bold
                        } else {
                            &self.fmt_ui
                        },
                        tr,
                        if is_last {
                            &b.text_primary
                        } else {
                            &b.text_secondary
                        },
                    );
                }
                if pos + 1 < chips.len() {
                    let sep = RectF::new(
                        chip_rect.right,
                        chip_rect.top,
                        chip_rect.right + CRUMB_SEP_WIDTH,
                        chip_rect.bottom,
                    );
                    icons::draw_chevron_right(ctx, sep, &b.text_muted);
                }
            }
        }

        // Right: Instant Filter / Search Box (`Ctrl+F`)
        let search_focused = matches!(vm.focus, FocusTarget::FilterInput(_));
        fill_rr(ctx, tb.search_box, Radii::SM, &b.surface_input);
        stroke_rr(
            ctx,
            tb.search_box,
            Radii::SM,
            if search_focused {
                &b.accent_primary
            } else {
                &b.border_subtle
            },
            1.0,
        );
        let mag_rect = RectF::new(
            tb.search_box.left + 6.0,
            tb.search_box.top + 6.0,
            tb.search_box.left + 22.0,
            tb.search_box.bottom - 6.0,
        );
        icons::draw_search(ctx, mag_rect, &b.text_muted);

        let query = &active_pvm.filter_query;
        let query_rect = RectF::new(
            mag_rect.right + 4.0,
            tb.search_box.top,
            tb.search_clear.left,
            tb.search_box.bottom,
        );
        if query.is_empty() && !search_focused {
            self.draw_text(
                ctx,
                i18n::filter_placeholder(self.lang),
                &self.fmt_ui_sm,
                query_rect,
                &b.text_muted,
            );
        } else {
            let shown = if search_focused {
                format!("{query}|")
            } else {
                query.clone()
            };
            self.draw_text(ctx, &shown, &self.fmt_ui, query_rect, &b.text_primary);
            if !query.is_empty() {
                if hover == Some(HitTarget::SearchClear) {
                    fill_rr(ctx, tb.search_clear, Radii::XS, &b.surface_hover);
                }
                icons::draw_close_x(ctx, tb.search_clear, &b.text_secondary, 3.2);
            }
        }

        // Far right action cluster: View Mode, Split Pane, Preview Pane, Theme
        let is_grid = vm.view_mode != ViewMode::Details;
        self.draw_icon_btn_bg(
            ctx,
            b,
            tb.btn_view_mode,
            hover == Some(HitTarget::ToggleViewMode),
            is_grid,
        );
        icons::draw_view_mode(
            ctx,
            tb.btn_view_mode,
            is_grid,
            if is_grid {
                &b.accent_primary
            } else {
                &b.text_primary
            },
        );

        self.draw_icon_btn_bg(
            ctx,
            b,
            tb.btn_history,
            hover == Some(HitTarget::ToggleHistory),
            vm.history.is_some(),
        );
        icons::draw_history_clock(
            ctx,
            tb.btn_history,
            if vm.history.is_some() {
                &b.accent_primary
            } else {
                &b.text_primary
            },
        );

        self.draw_icon_btn_bg(
            ctx,
            b,
            tb.btn_compare,
            hover == Some(HitTarget::ToggleCompare),
            vm.compare.is_some(),
        );
        if tb.btn_compare.width() >= 80.0 {
            self.draw_text(
                ctx,
                i18n::compare_button(self.lang),
                &self.fmt_ui_center,
                tb.btn_compare,
                if vm.compare.is_some() {
                    &b.accent_primary
                } else {
                    &b.text_primary
                },
            );
        } else {
            self.draw_text(
                ctx,
                "⇄",
                &self.fmt_ui_center,
                tb.btn_compare,
                &b.text_primary,
            );
        }

        self.draw_icon_btn_bg(
            ctx,
            b,
            tb.btn_assistant,
            hover == Some(HitTarget::ToggleAssistant),
            vm.dialog_assistant.open,
        );
        if tb.btn_assistant.width() >= 80.0 {
            self.draw_text(
                ctx,
                i18n::assistant_button(self.lang),
                &self.fmt_ui_center,
                tb.btn_assistant,
                if vm.dialog_assistant.open {
                    &b.accent_primary
                } else {
                    &b.text_primary
                },
            );
        } else {
            self.draw_text(
                ctx,
                if self.lang.is_zh() { "助" } else { "A" },
                &self.fmt_ui_center,
                tb.btn_assistant,
                &b.text_primary,
            );
        }

        let is_dual = vm.right.is_some();
        self.draw_icon_btn_bg(
            ctx,
            b,
            tb.btn_split,
            hover == Some(HitTarget::ToggleSplitPane),
            is_dual,
        );
        icons::draw_split_toggle(
            ctx,
            tb.btn_split,
            if is_dual {
                &b.accent_primary
            } else {
                &b.text_primary
            },
        );

        self.draw_icon_btn_bg(
            ctx,
            b,
            tb.btn_preview,
            hover == Some(HitTarget::TogglePreviewPane),
            vm.preview_pane_open,
        );
        icons::draw_preview_toggle(
            ctx,
            tb.btn_preview,
            if vm.preview_pane_open {
                &b.accent_primary
            } else {
                &b.text_primary
            },
        );

        self.draw_icon_btn_bg(
            ctx,
            b,
            tb.btn_lang,
            hover == Some(HitTarget::ToggleLanguage),
            self.lang.is_zh(),
        );
        self.draw_text(
            ctx,
            self.lang.button_label(),
            &self.fmt_ui_center,
            tb.btn_lang,
            if self.lang.is_zh() {
                &b.accent_primary
            } else {
                &b.text_primary
            },
        );

        self.draw_icon_btn_bg(
            ctx,
            b,
            tb.btn_theme,
            hover == Some(HitTarget::ToggleTheme),
            false,
        );
        icons::draw_theme_icon(
            ctx,
            tb.btn_theme,
            vm.theme == ThemeMode::Dark,
            &b.text_primary,
        );
    }

    fn draw_sidebar(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        sidebar: RectF,
        vm: &ViewModel,
        hover: Option<HitTarget>,
    ) {
        let active_path = &vm.active_pane_vm().path;
        for row in compute_sidebar_rows(sidebar, vm) {
            match row {
                SidebarRowLayout::Header { section, rect } => {
                    let title = i18n::sidebar_section(self.lang, section);
                    self.draw_text(ctx, title, &self.fmt_ui_section, rect, &b.text_muted);
                }
                SidebarRowLayout::Entry { index, rect } => {
                    let Some(entry) = vm.sidebar_entries.get(index) else {
                        continue;
                    };
                    let is_active = &entry.path == active_path;
                    let is_hover = hover == Some(HitTarget::SidebarItem { index });

                    if is_active {
                        fill_rr(ctx, rect, Radii::SM, &b.surface_selected);
                        let pill = RectF::new(
                            rect.left,
                            rect.top + 6.0,
                            rect.left + 3.0,
                            rect.bottom - 6.0,
                        );
                        fill_rr(ctx, pill, Radii::PILL, &b.accent_primary);
                    } else if is_hover {
                        fill_rr(ctx, rect, Radii::SM, &b.surface_hover);
                    }

                    let icon_rect = RectF::new(
                        rect.left + 10.0,
                        rect.top + 6.0,
                        rect.left + 26.0,
                        rect.top + 22.0,
                    );
                    let primary_brush = if entry.online {
                        &b.text_primary
                    } else {
                        &b.text_muted
                    };
                    icons::draw_sidebar_icon(
                        ctx,
                        icon_rect,
                        entry.icon,
                        &b.icon_folder_fill,
                        &b.icon_folder_stroke,
                        primary_brush,
                        if entry.online {
                            &b.accent_primary
                        } else {
                            &b.text_muted
                        },
                    );

                    let has_space = entry.usage_ratio().is_some();
                    let pct_w = if has_space { 34.0 } else { 0.0 };
                    let label_rect = RectF::new(
                        icon_rect.right + 8.0,
                        rect.top + 2.0,
                        (rect.right - 8.0 - pct_w).max(icon_rect.right + 40.0),
                        rect.top + 24.0,
                    );
                    let display_label = i18n::sidebar_label(self.lang, &entry.label, entry.online);
                    self.draw_text(
                        ctx,
                        &display_label,
                        if is_active {
                            &self.fmt_ui_bold
                        } else {
                            &self.fmt_ui
                        },
                        label_rect,
                        primary_brush,
                    );

                    // Per-drive remaining space: used % + 4px slim bar + explicit `free / total`
                    if let (Some(ratio), Some(free), Some(total)) =
                        (entry.usage_ratio(), entry.free_bytes, entry.total_bytes)
                    {
                        let bar_brush = if ratio >= 0.95 {
                            &b.status_danger
                        } else if ratio >= 0.85 {
                            &b.status_warning
                        } else {
                            &b.accent_primary
                        };
                        let pct_str = format!("{}%", (ratio * 100.0).round() as u32);
                        let pct_rect = RectF::new(
                            label_rect.right,
                            rect.top + 2.0,
                            rect.right - 8.0,
                            rect.top + 24.0,
                        );
                        self.draw_text_tnum(
                            ctx,
                            &pct_str,
                            &self.fmt_tnum_right,
                            pct_rect,
                            if ratio >= 0.85 {
                                bar_brush
                            } else {
                                &b.text_muted
                            },
                        );

                        let bar_top = rect.top + 27.0;
                        let bar_bg = RectF::new(
                            icon_rect.right + 8.0,
                            bar_top,
                            rect.right - 10.0,
                            bar_top + 4.0,
                        );
                        fill_rr(ctx, bar_bg, Radii::PILL, &b.border_strong);
                        let fill_w = (bar_bg.width() * ratio).max(4.0);
                        let bar_fill = RectF::new(
                            bar_bg.left,
                            bar_bg.top,
                            bar_bg.left + fill_w,
                            bar_bg.bottom,
                        );
                        fill_rr(ctx, bar_fill, Radii::PILL, bar_brush);

                        let cap_str = i18n::drive_capacity_line(
                            self.lang,
                            &format_size(free),
                            &format_size(total),
                        );
                        let cap_rect = RectF::new(
                            icon_rect.right + 8.0,
                            bar_bg.bottom + 2.0,
                            rect.right - 8.0,
                            rect.bottom - 2.0,
                        );
                        self.draw_text_tnum(
                            ctx,
                            &cap_str,
                            &self.fmt_ui_sm,
                            cap_rect,
                            &b.text_secondary,
                        );
                    }
                }
            }
        }
    }

    fn draw_pane(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        pl: &PaneLayout,
        pvm: &PaneViewModel,
        vm: &ViewModel,
        hover: Option<HitTarget>,
    ) {
        // Optional per-pane mini tab bar when in dual-pane split mode
        if let Some(hdr) = pl.pane_header {
            let (tabs, plus_rect) = compute_tab_rects(hdr, pvm);
            for (idx, tr) in tabs.iter().enumerate() {
                let Some(tab) = pvm.tabs.get(idx) else {
                    continue;
                };
                if tab.active {
                    fill_rr(
                        ctx,
                        tr.chip,
                        Radii::XS,
                        if pvm.active {
                            &b.accent_subtle
                        } else {
                            &b.surface_hover
                        },
                    );
                }
                let tr_text = RectF::new(
                    tr.chip.left + 8.0,
                    tr.chip.top,
                    tr.chip.right - 8.0,
                    tr.chip.bottom,
                );
                self.draw_text(
                    ctx,
                    i18n::tab_or_crumb_label(self.lang, &tab.title),
                    if tab.active && pvm.active {
                        &self.fmt_ui_bold
                    } else {
                        &self.fmt_ui_sm
                    },
                    tr_text,
                    if pvm.active {
                        &b.text_primary
                    } else {
                        &b.text_secondary
                    },
                );
            }
            if hover == Some(HitTarget::NewTabButton { pane: pl.pane }) {
                fill_rr(ctx, plus_rect, Radii::XS, &b.surface_hover);
            }
            icons::draw_plus(ctx, plus_rect, &b.text_muted);

            // Subtle active pane top accent bar for instant split-pane focus clarity
            if pvm.active {
                let bar = RectF::new(hdr.left + 8.0, hdr.top, hdr.right - 8.0, hdr.top + 2.0);
                fill_rect(ctx, bar, &b.accent_primary);
            }
            draw_hline(ctx, hdr.left, hdr.right, hdr.bottom, &b.border_subtle);
        }

        // Column headers (Details View)
        if pl.column_header.height() > 0.0 {
            self.draw_column_header(ctx, b, pl, pvm, hover);
        }

        // Clipped virtualized list / grid viewport
        // SAFETY: Axis-aligned clip keeps rows cleanly within `list_viewport`.
        unsafe {
            ctx.PushAxisAlignedClip(&to_d2d_rect(pl.list_viewport), D2D1_ANTIALIAS_MODE_ALIASED);
        }

        if let Some(err) = &pvm.error {
            let r = RectF::new(
                pl.list_viewport.left + 16.0,
                pl.list_viewport.top + 16.0,
                pl.list_viewport.right - 16.0,
                pl.list_viewport.top + 48.0,
            );
            self.draw_text(ctx, err, &self.fmt_ui, r, &b.status_danger);
        } else if pvm.visible_items == 0 {
            let msg = if pvm.loading {
                i18n::loading_directory(self.lang)
            } else {
                i18n::empty_folder(self.lang)
            };
            let r = RectF::new(
                pl.list_viewport.left + 16.0,
                pl.list_viewport.top + 16.0,
                pl.list_viewport.right - 16.0,
                pl.list_viewport.top + 48.0,
            );
            self.draw_text(ctx, msg, &self.fmt_ui, r, &b.text_muted);
        } else {
            match vm.view_mode {
                ViewMode::Details => self.draw_details_rows(ctx, b, pl, pvm, vm, hover),
                ViewMode::Grid | ViewMode::Gallery => {
                    self.draw_grid_tiles(ctx, b, pl, pvm, vm, hover)
                }
            }
        }

        // SAFETY: Pairs with `PushAxisAlignedClip`.
        unsafe { ctx.PopAxisAlignedClip() };

        // Custom vertical scrollbar thumb
        let content_h = pane_content_height(pl, pvm, vm);
        if let Some(thumb) = compute_scrollbar_thumb(
            pl.scrollbar_track,
            pvm.scroll_offset_px,
            pl.list_viewport.height(),
            content_h,
        ) {
            let sb_hover = hover == Some(HitTarget::ScrollbarTrack { pane: pl.pane });
            fill_rr(
                ctx,
                thumb,
                Radii::PILL,
                if sb_hover {
                    &b.text_secondary
                } else {
                    &b.border_strong
                },
            );
        }
    }

    fn draw_column_header(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        pl: &PaneLayout,
        pvm: &PaneViewModel,
        hover: Option<HitTarget>,
    ) {
        let ch = pl.column_header;
        let arrow = match pvm.sort.direction {
            SortDirection::Ascending => " \u{25B4}",
            SortDirection::Descending => " \u{25BE}",
        };
        let label_for = |key: SortKey, base: &str| -> String {
            if pvm.sort.key == key {
                format!("{base}{arrow}")
            } else {
                base.to_owned()
            }
        };

        let cols = [
            (
                SortKey::Name,
                RectF::new(ch.left + Spacing::S12, ch.top, pl.col_name_end, ch.bottom),
                &self.fmt_ui_bold,
            ),
            (
                SortKey::Modified,
                RectF::new(pl.col_name_end, ch.top, pl.col_modified_end, ch.bottom),
                &self.fmt_ui_bold,
            ),
            (
                SortKey::Extension,
                RectF::new(pl.col_modified_end, ch.top, pl.col_type_end, ch.bottom),
                &self.fmt_ui_bold,
            ),
            (
                SortKey::Size,
                RectF::new(pl.col_type_end, ch.top, pl.col_size_end, ch.bottom),
                &self.fmt_tnum_right,
            ),
        ];

        for (key, rect, fmt) in cols {
            if rect.width() < 24.0 {
                continue;
            }
            if hover == Some(HitTarget::SortHeader { pane: pl.pane, key }) {
                fill_rect(ctx, rect, &b.surface_hover);
            }
            let text = label_for(key, i18n::column_name(self.lang, key));
            self.draw_text(ctx, &text, fmt, rect, &b.text_secondary);
        }

        draw_hline(ctx, ch.left, ch.right, ch.bottom, &b.border_subtle);
    }

    fn draw_details_rows(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        pl: &PaneLayout,
        pvm: &PaneViewModel,
        vm: &ViewModel,
        hover: Option<HitTarget>,
    ) {
        let row_h = vm.density.row_height();
        let icon_sz = vm.density.icon_size();
        let row_fmt = match vm.density {
            RowDensity::Compact => &self.fmt_row_compact,
            RowDensity::Default => &self.fmt_row_default,
            RowDensity::Comfortable => &self.fmt_row_comfortable,
        };

        let first_row = (pvm.scroll_offset_px / row_h).floor().max(0.0) as usize;
        let visible_count = (pl.list_viewport.height() / row_h).ceil() as usize + 2;
        let end_row = (first_row + visible_count).min(pvm.visible_items);

        let max_name_chars =
            ((pl.col_name_end - pl.list_viewport.left - 44.0) / 7.5).max(12.0) as usize;

        for row_idx in first_row..end_row {
            let Some(row) = pvm.visible_row(row_idx) else {
                continue;
            };
            let y = pl.list_viewport.top + (row_idx as f32 * row_h) - pvm.scroll_offset_px;
            let row_rect = RectF::new(
                pl.list_viewport.left + Spacing::S4,
                y + 1.0,
                pl.list_viewport.right - Spacing::S4,
                y + row_h - 1.0,
            );
            let is_hover = hover
                == Some(HitTarget::FileRow {
                    pane: pl.pane,
                    row: row_idx,
                });

            // Active vs Dimmed Inactive split-pane selection (`DESIGN_SYSTEM.md` §1.4)
            if row.selected {
                fill_rr(
                    ctx,
                    row_rect,
                    Radii::SM,
                    if pvm.active {
                        &b.surface_selected
                    } else {
                        &b.surface_selected_unfocused
                    },
                );
            } else if is_hover {
                fill_rr(ctx, row_rect, Radii::SM, &b.surface_hover);
            }

            if row.focused && pvm.active {
                stroke_rr(ctx, row_rect, Radii::SM, &b.accent_primary, 1.0);
            }

            // Crisp vector file-type icon
            let icon_top = y + (row_h - icon_sz) * 0.5;
            let icon_rect = RectF::new(
                row_rect.left + Spacing::S8,
                icon_top,
                row_rect.left + Spacing::S8 + icon_sz,
                icon_top + icon_sz,
            );
            let file_accent = file_accent_brush(b, row.extension);
            icons::draw_file_icon(
                ctx,
                icon_rect,
                row.kind,
                row.extension,
                icons::FileIconBrushes {
                    folder_fill: &b.icon_folder_fill,
                    folder_stroke: &b.icon_folder_stroke,
                    accent: file_accent,
                    muted: &b.text_muted,
                },
            );

            let is_renaming = vm
                .inline_rename
                .as_ref()
                .is_some_and(|r| r.pane == pvm.id && r.entry_idx == row.entry_index);
            let name_rect = RectF::new(
                icon_rect.right + Spacing::S8,
                y,
                pl.col_name_end - Spacing::S8,
                y + row_h,
            );

            if let (true, Some(rename)) = (is_renaming, vm.inline_rename.as_ref()) {
                self.draw_inline_rename_box(ctx, b, name_rect, rename, row_fmt);
            } else {
                let truncated = truncate_preserving_ext(row.name, max_name_chars);
                let label = match row.cloud_status {
                    CloudStatus::Dehydrated => {
                        format!(
                            "{truncated}  [{}]",
                            i18n::cloud_tag(self.lang, CloudStatus::Dehydrated)
                        )
                    }
                    CloudStatus::Pinned => {
                        format!(
                            "{truncated}  [{}]",
                            i18n::cloud_tag(self.lang, CloudStatus::Pinned)
                        )
                    }
                    _ => truncated,
                };
                let text_brush = if row.is_cut {
                    &b.text_primary_cut
                } else {
                    &b.text_primary
                };
                self.draw_text(ctx, &label, row_fmt, name_rect, text_brush);
            }

            // Look up matching drive capacity when browsing "This PC / Volumes" (`VfsScheme::Virtual`).
            let drive_match = if pvm.path.is_virtual() {
                let target_path = pvm.path.join(row.name);
                vm.sidebar_entries
                    .iter()
                    .find(|e| e.section == SidebarSection::Drives && e.path == target_path)
            } else {
                None
            };

            // Date Modified column (or drive free/total capacity when in "This PC")
            if pl.col_modified_end - pl.col_name_end > 40.0 {
                if let Some(drv) = drive_match {
                    if let (Some(free), Some(total)) = (drv.free_bytes, drv.total_bytes) {
                        let cap_str = i18n::drive_capacity_line(
                            self.lang,
                            &format_size(free),
                            &format_size(total),
                        );
                        self.draw_text_tnum(
                            ctx,
                            &cap_str,
                            &self.fmt_tnum_left,
                            RectF::new(
                                pl.col_name_end,
                                y,
                                pl.col_modified_end - Spacing::S8,
                                y + row_h,
                            ),
                            &b.text_secondary,
                        );
                    }
                } else if row.modified_ns > 0 {
                    let date_str = format_unix_ns(row.modified_ns);
                    self.draw_text_tnum(
                        ctx,
                        &date_str,
                        &self.fmt_tnum_left,
                        RectF::new(
                            pl.col_name_end,
                            y,
                            pl.col_modified_end - Spacing::S8,
                            y + row_h,
                        ),
                        &b.text_secondary,
                    );
                }
            }

            // Type column
            if pl.col_type_end - pl.col_modified_end > 30.0 {
                let kind_str = if let Some(drv) = drive_match {
                    i18n::kind_drive(
                        self.lang,
                        drv.icon == core_state::SidebarIcon::RemovableDrive,
                    )
                } else if row.kind.is_dir_like() {
                    i18n::kind_folder(self.lang)
                } else if !row.extension.is_empty() {
                    row.extension
                } else {
                    i18n::kind_file(self.lang)
                };
                self.draw_text(
                    ctx,
                    kind_str,
                    &self.fmt_ui_sm,
                    RectF::new(
                        pl.col_modified_end,
                        y,
                        pl.col_type_end - Spacing::S8,
                        y + row_h,
                    ),
                    &b.text_secondary,
                );
            }

            // Size column (`tnum` aligned; shows file size, async folder size, or drive free space!)
            let display_size = if let Some(drv) = drive_match {
                drv.free_bytes.map(|free| (free, &b.accent_primary))
            } else if !row.kind.is_dir_like() {
                Some((row.size, &b.text_secondary))
            } else {
                row.computed_folder_size.map(|sz| (sz, &b.text_muted))
            };
            if let Some((sz, brush)) = display_size {
                let size_str = format_size(sz);
                self.draw_text_tnum(
                    ctx,
                    &size_str,
                    &self.fmt_tnum_right,
                    RectF::new(pl.col_type_end, y, pl.col_size_end, y + row_h),
                    brush,
                );
            }
        }
    }

    fn draw_grid_tiles(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        pl: &PaneLayout,
        pvm: &PaneViewModel,
        vm: &ViewModel,
        hover: Option<HitTarget>,
    ) {
        let cols = grid_columns(pl.list_viewport.width());
        let tile_w = ChromeMetrics::GRID_TILE_WIDTH;
        let tile_h = ChromeMetrics::GRID_TILE_HEIGHT;
        let gap = ChromeMetrics::GRID_GAP;
        let step_x = tile_w + gap;
        let step_y = tile_h + gap;

        let first_grid_row = (pvm.scroll_offset_px / step_y).floor().max(0.0) as usize;
        let visible_rows = (pl.list_viewport.height() / step_y).ceil() as usize + 2;
        let start_idx = first_grid_row * cols;
        let end_idx = ((first_grid_row + visible_rows) * cols).min(pvm.visible_items);

        for idx in start_idx..end_idx {
            let Some(row) = pvm.visible_row(idx) else {
                continue;
            };
            let grid_r = idx / cols;
            let grid_c = idx % cols;
            let x = pl.list_viewport.left + gap + grid_c as f32 * step_x;
            let y = pl.list_viewport.top + gap + grid_r as f32 * step_y - pvm.scroll_offset_px;
            let tile = RectF::new(x, y, x + tile_w, y + tile_h);
            let is_hover = hover
                == Some(HitTarget::FileRow {
                    pane: pl.pane,
                    row: idx,
                });

            if row.selected {
                fill_rr(
                    ctx,
                    tile,
                    Radii::MD,
                    if pvm.active {
                        &b.surface_selected
                    } else {
                        &b.surface_selected_unfocused
                    },
                );
                stroke_rr(ctx, tile, Radii::MD, &b.accent_primary, 1.2);
            } else if is_hover {
                fill_rr(ctx, tile, Radii::MD, &b.surface_hover);
                stroke_rr(ctx, tile, Radii::MD, &b.border_subtle, 1.0);
            } else {
                fill_rr(ctx, tile, Radii::MD, &b.surface_input);
                stroke_rr(ctx, tile, Radii::MD, &b.border_subtle, 1.0);
            }

            // Thumbnail preview card (`radius.md = 8px`)
            let thumb_rect = RectF::new(
                tile.left + 8.0,
                tile.top + 8.0,
                tile.right - 8.0,
                tile.bottom - 38.0,
            );
            fill_rr(ctx, thumb_rect, Radii::SM, &b.surface_backdrop);
            let icon_box = RectF::new(
                (thumb_rect.left + thumb_rect.right - 44.0) * 0.5,
                (thumb_rect.top + thumb_rect.bottom - 44.0) * 0.5,
                (thumb_rect.left + thumb_rect.right + 44.0) * 0.5,
                (thumb_rect.top + thumb_rect.bottom + 44.0) * 0.5,
            );
            icons::draw_file_icon(
                ctx,
                icon_box,
                row.kind,
                row.extension,
                icons::FileIconBrushes {
                    folder_fill: &b.icon_folder_fill,
                    folder_stroke: &b.icon_folder_stroke,
                    accent: file_accent_brush(b, row.extension),
                    muted: &b.text_muted,
                },
            );

            // File extension badge in corner
            if !row.extension.is_empty() {
                let badge = RectF::new(
                    thumb_rect.right - 42.0,
                    thumb_rect.bottom - 20.0,
                    thumb_rect.right - 4.0,
                    thumb_rect.bottom - 4.0,
                );
                fill_rr(ctx, badge, Radii::XS, &b.surface_elevated);
                self.draw_text(
                    ctx,
                    &row.extension.to_ascii_uppercase(),
                    &self.fmt_ui_center,
                    badge,
                    &b.text_secondary,
                );
            }

            // Label (in Borderless Gallery mode, shown on hover/selection)
            if vm.view_mode == ViewMode::Grid || row.selected || is_hover {
                let lbl = truncate_preserving_ext(row.name, 16);
                let lbl_rect = RectF::new(
                    tile.left + 8.0,
                    thumb_rect.bottom + 4.0,
                    tile.right - 8.0,
                    tile.bottom - 4.0,
                );
                self.draw_text(
                    ctx,
                    &lbl,
                    &self.fmt_ui_center,
                    lbl_rect,
                    if row.is_cut {
                        &b.text_primary_cut
                    } else {
                        &b.text_primary
                    },
                );
            }
        }
    }

    fn draw_inline_rename_box(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        rect: RectF,
        rename: &InlineRenameState,
        fmt: &IDWriteTextFormat,
    ) {
        let box_rect = rect.inset(0.0, 2.0);
        fill_rr(ctx, box_rect, Radii::XS, &b.surface_elevated);
        stroke_rr(ctx, box_rect, Radii::XS, &b.accent_primary, 1.5);

        // Highlight selected stem characters when `selection_end > selection_start`
        if rename.selection_end > rename.selection_start {
            let sel_w = ((rename.selection_end - rename.selection_start) as f32 * 7.2)
                .min(box_rect.width() - 12.0);
            let sel_rect = RectF::new(
                box_rect.left + 4.0,
                box_rect.top + 3.0,
                box_rect.left + 4.0 + sel_w,
                box_rect.bottom - 3.0,
            );
            fill_rr(ctx, sel_rect, 2.0, &b.accent_subtle);
        }

        let display = if rename.ime_composition.is_empty() {
            format!("{}|", rename.text)
        } else {
            format!("{} [{}]|", rename.text, rename.ime_composition)
        };
        let text_rect = RectF::new(
            box_rect.left + 6.0,
            box_rect.top,
            box_rect.right - 6.0,
            box_rect.bottom,
        );
        self.draw_text(ctx, &display, fmt, text_rect, &b.text_primary);
    }

    fn draw_preview_pane(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        rect: RectF,
        vm: &ViewModel,
    ) {
        fill_rr(ctx, rect, Radii::MD, &b.surface_canvas);
        stroke_rr(ctx, rect, Radii::MD, &b.border_subtle, 1.0);

        let hdr = RectF::new(
            rect.left + Spacing::S12,
            rect.top + Spacing::S8,
            rect.right - Spacing::S12,
            rect.top + 30.0,
        );
        self.draw_text(
            ctx,
            i18n::preview_header(self.lang),
            &self.fmt_ui_section,
            hdr,
            &b.text_muted,
        );
        draw_hline(
            ctx,
            rect.left,
            rect.right,
            hdr.bottom + 4.0,
            &b.border_subtle,
        );

        let active = vm.active_pane_vm();
        let Some(row) = active.focused_visible_row() else {
            self.draw_text(
                ctx,
                i18n::preview_empty(self.lang),
                &self.fmt_ui_sm,
                RectF::new(
                    rect.left + Spacing::S12,
                    hdr.bottom + Spacing::S16,
                    rect.right - Spacing::S12,
                    hdr.bottom + 40.0,
                ),
                &b.text_muted,
            );
            return;
        };

        // Preview Hero Card
        let hero = RectF::new(
            rect.left + Spacing::S12,
            hdr.bottom + Spacing::S12,
            rect.right - Spacing::S12,
            hdr.bottom + 156.0,
        );
        fill_rr(ctx, hero, Radii::MD, &b.surface_input);
        let icon_box = RectF::new(
            (hero.left + hero.right - 64.0) * 0.5,
            (hero.top + hero.bottom - 64.0) * 0.5,
            (hero.left + hero.right + 64.0) * 0.5,
            (hero.top + hero.bottom + 64.0) * 0.5,
        );
        icons::draw_file_icon(
            ctx,
            icon_box,
            row.kind,
            row.extension,
            icons::FileIconBrushes {
                folder_fill: &b.icon_folder_fill,
                folder_stroke: &b.icon_folder_stroke,
                accent: file_accent_brush(b, row.extension),
                muted: &b.text_muted,
            },
        );

        let name_y = hero.bottom + Spacing::S12;
        let trunc = truncate_preserving_ext(row.name, 28);
        self.draw_text(
            ctx,
            &trunc,
            &self.fmt_ui_bold,
            RectF::new(
                rect.left + Spacing::S12,
                name_y,
                rect.right - Spacing::S12,
                name_y + 22.0,
            ),
            &b.text_primary,
        );

        let mut meta_y = name_y + 30.0;
        let (k_kind, k_size, k_mod, k_cloud) = i18n::preview_meta_keys(self.lang);
        let meta_rows = [
            (
                k_kind,
                if row.kind.is_dir_like() {
                    i18n::kind_folder(self.lang).to_owned()
                } else if row.extension.is_empty() {
                    i18n::kind_file(self.lang).to_owned()
                } else if self.lang.is_zh() {
                    format!("{} 文件", row.extension.to_ascii_uppercase())
                } else {
                    format!("{} File", row.extension.to_ascii_uppercase())
                },
            ),
            (
                k_size,
                if row.kind.is_dir_like() {
                    row.computed_folder_size
                        .map(format_size)
                        .unwrap_or_else(|| "--".to_owned())
                } else {
                    format_size(row.size)
                },
            ),
            (
                k_mod,
                if row.modified_ns > 0 {
                    format_unix_ns(row.modified_ns)
                } else {
                    "--".to_owned()
                },
            ),
            (
                k_cloud,
                i18n::cloud_tag(self.lang, row.cloud_status).to_owned(),
            ),
        ];
        for (k, v) in meta_rows {
            self.draw_text(
                ctx,
                k,
                &self.fmt_ui_sm,
                RectF::new(
                    rect.left + Spacing::S12,
                    meta_y,
                    rect.left + 90.0,
                    meta_y + 22.0,
                ),
                &b.text_muted,
            );
            self.draw_text_tnum(
                ctx,
                &v,
                &self.fmt_tnum_right,
                RectF::new(
                    rect.left + 92.0,
                    meta_y,
                    rect.right - Spacing::S12,
                    meta_y + 22.0,
                ),
                &b.text_primary,
            );
            meta_y += 24.0;
        }

        // MotW-safe UTF-8 text/code snippet preview card (`MED-01`)
        if let Some(snippet) = &vm.preview_snippet {
            let focused_path = active.path.join(row.name);
            if snippet.path == focused_path && rect.bottom - meta_y > 72.0 {
                let code_box = RectF::new(
                    rect.left + Spacing::S12,
                    meta_y + Spacing::S8,
                    rect.right - Spacing::S12,
                    rect.bottom - Spacing::S12,
                );
                fill_rr(ctx, code_box, Radii::SM, &b.surface_input);
                stroke_rr(ctx, code_box, Radii::SM, &b.border_subtle, 1.0);

                if let Some(image) = &snippet.image {
                    use windows::Win32::Graphics::{
                        Direct2D::{
                            Common::{
                                D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
                            },
                            D2D1_BITMAP_PROPERTIES1, D2D1_INTERPOLATION_MODE_LINEAR,
                        },
                        Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
                    };
                    let (width, height) = (image.width, image.height);
                    if width > 0
                        && height > 0
                        && width <= 384
                        && height <= 384
                        && image.bgra.len() == (width * height * 4) as usize
                    {
                        let props = D2D1_BITMAP_PROPERTIES1 {
                            pixelFormat: D2D1_PIXEL_FORMAT {
                                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                            },
                            dpiX: 96.0,
                            dpiY: 96.0,
                            ..Default::default()
                        };
                        let space = code_box.inset(Spacing::S8, Spacing::S8);
                        let scale =
                            (space.width() / width as f32).min(space.height() / height as f32);
                        let x = space.left + (space.width() - scale * width as f32) * 0.5;
                        let dest = to_d2d_rect(RectF::new(
                            x,
                            space.top,
                            x + width as f32 * scale,
                            space.top + height as f32 * scale,
                        ));
                        // SAFETY: dimensions and byte count checked above. D2D copies from the
                        // live immutable buffer; bitmap and destination outlive this draw call.
                        unsafe {
                            if let Ok(bmp) = ctx.CreateBitmap(
                                D2D_SIZE_U { width, height },
                                Some(image.bgra.as_ptr().cast()),
                                width * 4,
                                &props,
                            ) {
                                ctx.DrawBitmap(
                                    &bmp,
                                    Some(&dest),
                                    1.0,
                                    D2D1_INTERPOLATION_MODE_LINEAR,
                                    None,
                                    None,
                                );
                            }
                        }
                    }
                    return;
                }
                // SAFETY: Clip lines strictly inside the preview card.
                unsafe {
                    ctx.PushAxisAlignedClip(
                        &to_d2d_rect(code_box.inset(6.0, 6.0)),
                        D2D1_ANTIALIAS_MODE_ALIASED,
                    );
                }
                let mut ly = code_box.top + 8.0;
                for line_str in snippet.text.lines().take(18) {
                    if ly + 16.0 > code_box.bottom - 4.0 {
                        break;
                    }
                    self.draw_text(
                        ctx,
                        line_str,
                        &self.fmt_code,
                        RectF::new(code_box.left + 8.0, ly, code_box.right - 8.0, ly + 16.0),
                        &b.text_secondary,
                    );
                    ly += 16.0;
                }
                // SAFETY: Pairs with `PushAxisAlignedClip`.
                unsafe { ctx.PopAxisAlignedClip() };
            }
        }
    }

    fn draw_toast_capsule(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        layout: &WindowLayout,
        toast: &ToastMessage,
        drawer_open: bool,
    ) {
        let toast_text = i18n::translate_toast(self.lang, &toast.text);
        let text_width: f32 = toast_text
            .chars()
            .map(|ch| if ch.is_ascii() { 7.2 } else { 13.2 })
            .sum();
        let est_w = (text_width + 52.0).clamp(200.0, 720.0);
        let w = est_w.min(layout.width - 32.0);
        let h = 34.0;
        let left = (layout.width - w) * 0.5;
        let bottom_offset = if drawer_open { 164.0 } else { Spacing::S12 };
        let bottom = layout.status_bar.bounds.top - bottom_offset;
        let top = (bottom - h).max(layout.toolbar.bounds.bottom + 8.0);
        let pill = RectF::new(left, top, left + w, bottom);

        let shadow = RectF::new(
            pill.left + 2.0,
            pill.top + 3.0,
            pill.right + 2.0,
            pill.bottom + 5.0,
        );
        fill_rr(ctx, shadow, Radii::PILL, &b.shadow_overlay);
        fill_rr(ctx, pill, Radii::PILL, &b.surface_elevated);
        stroke_rr(ctx, pill, Radii::PILL, &b.border_strong, 1.0);

        let dot_brush = match toast.level {
            ToastLevel::Info => &b.accent_primary,
            ToastLevel::Success => &b.status_success,
            ToastLevel::Warning => &b.status_warning,
            ToastLevel::Error => &b.status_danger,
        };
        let dot = RectF::new(
            pill.left + 12.0,
            pill.top + 13.0,
            pill.left + 20.0,
            pill.top + 21.0,
        );
        fill_rr(ctx, dot, Radii::PILL, dot_brush);

        self.draw_text(
            ctx,
            &toast_text,
            &self.fmt_ui_bold,
            RectF::new(pill.left + 28.0, pill.top, pill.right - 14.0, pill.bottom),
            &b.text_primary,
        );
    }

    fn draw_command_palette(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        layout: &WindowLayout,
        vm: &ViewModel,
        hover: Option<HitTarget>,
    ) {
        let Some(pl) = compute_command_palette_layout(layout.width, layout.height, vm) else {
            return;
        };
        let Some(pal) = &vm.command_palette else {
            return;
        };

        // Soft elevation shadow & floating elevated card
        let shadow = RectF::new(
            pl.card.left + 4.0,
            pl.card.top + 8.0,
            pl.card.right + 4.0,
            pl.card.bottom + 12.0,
        );
        fill_rr(ctx, shadow, Radii::MD, &b.shadow_overlay);
        fill_rr(ctx, pl.card, Radii::MD, &b.surface_elevated);
        stroke_rr(ctx, pl.card, Radii::MD, &b.border_strong, 1.0);

        // Input bar with search icon + query text + backend badge
        let mag = RectF::new(
            pl.input_row.left + 14.0,
            pl.input_row.top + 13.0,
            pl.input_row.left + 32.0,
            pl.input_row.bottom - 13.0,
        );
        icons::draw_search(ctx, mag, &b.accent_primary);

        let input_text_rect = RectF::new(
            mag.right + 10.0,
            pl.input_row.top,
            pl.badge_rect.left - 8.0,
            pl.input_row.bottom,
        );
        if pal.query.is_empty() {
            self.draw_text(
                ctx,
                i18n::palette_placeholder(self.lang),
                &self.fmt_ui,
                input_text_rect,
                &b.text_muted,
            );
        } else {
            let shown = format!("{}|", pal.query);
            self.draw_text(
                ctx,
                &shown,
                &self.fmt_ui_bold,
                input_text_rect,
                &b.text_primary,
            );
        }

        // Backend pill badge (`Everything IPC` or `Fast Index`)
        fill_rr(ctx, pl.badge_rect, Radii::PILL, &b.accent_subtle);
        self.draw_text(
            ctx,
            i18n::backend_label(self.lang, &pal.backend_label),
            &self.fmt_ui_center,
            pl.badge_rect,
            &b.accent_primary,
        );
        draw_hline(
            ctx,
            pl.card.left,
            pl.card.right,
            pl.input_row.bottom,
            &b.border_subtle,
        );

        if pal.results.is_empty() {
            let msg = i18n::palette_empty_msg(self.lang, pal.loading, pal.query.is_empty());
            self.draw_text(
                ctx,
                msg,
                &self.fmt_ui_sm,
                RectF::new(
                    pl.card.left + 16.0,
                    pl.input_row.bottom + 8.0,
                    pl.card.right - 16.0,
                    pl.input_row.bottom + 36.0,
                ),
                &b.text_muted,
            );
            return;
        }

        for (idx, row_rect) in pl.rows {
            let Some(hit) = pal.results.get(idx) else {
                continue;
            };
            let is_sel = idx == pal.selected;
            let is_hover = hover == Some(HitTarget::PaletteHit { index: idx });
            if is_sel {
                fill_rr(ctx, row_rect, Radii::SM, &b.surface_selected);
                let pill = RectF::new(
                    row_rect.left + 2.0,
                    row_rect.top + 8.0,
                    row_rect.left + 5.0,
                    row_rect.bottom - 8.0,
                );
                fill_rr(ctx, pill, Radii::PILL, &b.accent_primary);
            } else if is_hover {
                fill_rr(ctx, row_rect, Radii::SM, &b.surface_hover);
            }

            let icon_rect = RectF::new(
                row_rect.left + 12.0,
                row_rect.top + 12.0,
                row_rect.left + 32.0,
                row_rect.bottom - 12.0,
            );
            let name = hit.path.file_name();
            let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
            icons::draw_file_icon(
                ctx,
                icon_rect,
                if hit.is_dir {
                    core_model::EntryKind::Directory
                } else {
                    core_model::EntryKind::File
                },
                ext,
                icons::FileIconBrushes {
                    folder_fill: &b.icon_folder_fill,
                    folder_stroke: &b.icon_folder_stroke,
                    accent: file_accent_brush(b, ext),
                    muted: &b.text_muted,
                },
            );

            let text_left = icon_rect.right + 10.0;
            let size_left = row_rect.right - 84.0;
            self.draw_text(
                ctx,
                &truncate_preserving_ext(name, 46),
                &self.fmt_ui_bold,
                RectF::new(
                    text_left,
                    row_rect.top + 4.0,
                    size_left,
                    row_rect.top + 22.0,
                ),
                &b.text_primary,
            );
            let parent_disp = hit
                .path
                .parent()
                .map(|p| p.to_platform_display(true))
                .unwrap_or_default();
            self.draw_text(
                ctx,
                &truncate_preserving_ext(&parent_disp, 56),
                &self.fmt_ui_sm,
                RectF::new(
                    text_left,
                    row_rect.top + 22.0,
                    size_left,
                    row_rect.bottom - 4.0,
                ),
                &b.text_muted,
            );
            if !hit.is_dir && hit.size > 0 {
                self.draw_text_tnum(
                    ctx,
                    &format_size(hit.size),
                    &self.fmt_tnum_right,
                    RectF::new(
                        size_left,
                        row_rect.top,
                        row_rect.right - 12.0,
                        row_rect.bottom,
                    ),
                    &b.text_secondary,
                );
            }
        }
    }

    fn draw_status_bar(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        layout: &WindowLayout,
        vm: &ViewModel,
        hover: Option<HitTarget>,
    ) {
        let sb = &layout.status_bar;
        let active = vm.active_pane_vm();

        // Left: Total item count + selected count & exact total size (`tnum`)
        let left_str = i18n::status_items(
            self.lang,
            &format_thousands(active.visible_items),
            active.selected_count,
            &format_thousands(active.selected_count),
            &format_size(active.selected_bytes),
        );
        self.draw_text_tnum(
            ctx,
            &left_str,
            &self.fmt_tnum_left,
            sb.left_text,
            &b.text_secondary,
        );

        // Center: Compact inline Transfer Queue progress pill
        if let Some(job) = vm.transfer_jobs.first() {
            let pill = sb.transfer_pill;
            fill_rr(
                ctx,
                pill,
                Radii::PILL,
                if hover == Some(HitTarget::TransferPill) {
                    &b.surface_hover
                } else {
                    &b.surface_input
                },
            );
            stroke_rr(ctx, pill, Radii::PILL, &b.border_subtle, 1.0);
            let pct = (job.progress.clamp(0.0, 1.0) * 100.0).round() as u32;
            let pill_label = format!(
                "{}  {}%",
                if job.paused {
                    i18n::transfer_paused(self.lang)
                } else {
                    &job.title
                },
                pct
            );
            self.draw_text_tnum(
                ctx,
                &pill_label,
                &self.fmt_ui_center,
                pill.inset(10.0, 0.0),
                &b.text_primary,
            );
        }

        // Right: Free disk space (`tnum`) + Density quick toggle
        if let Some(free) = active.volume_free_bytes {
            let free_str = i18n::status_free(self.lang, &format_size(free));
            self.draw_text_tnum(
                ctx,
                &free_str,
                &self.fmt_tnum_right,
                sb.right_space,
                &b.text_secondary,
            );
        }

        fill_rr(
            ctx,
            sb.btn_density,
            Radii::XS,
            if hover == Some(HitTarget::CycleDensity) {
                &b.surface_hover
            } else {
                &b.surface_input
            },
        );
        self.draw_text(
            ctx,
            i18n::density_label(self.lang, vm.density),
            &self.fmt_ui_center,
            sb.btn_density,
            &b.text_secondary,
        );
    }

    fn draw_transfer_drawer(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        layout: &WindowLayout,
        vm: &ViewModel,
    ) {
        let drawer_w = 380.0f32.min(layout.width - 32.0);
        let drawer_h = 38.0 + vm.transfer_jobs.len() as f32 * 52.0;
        let left = (layout.width - drawer_w) * 0.5;
        let bottom = layout.status_bar.bounds.top - Spacing::S8;
        let top = (bottom - drawer_h).max(layout.toolbar.bounds.bottom + 8.0);
        let card = RectF::new(left, top, left + drawer_w, bottom);

        // Soft elevation shadow
        let shadow = RectF::new(
            card.left + 2.0,
            card.top + 4.0,
            card.right + 2.0,
            card.bottom + 6.0,
        );
        fill_rr(ctx, shadow, Radii::MD, &b.shadow_overlay);
        fill_rr(ctx, card, Radii::MD, &b.surface_elevated);
        stroke_rr(ctx, card, Radii::MD, &b.border_strong, 1.0);

        self.draw_text(
            ctx,
            i18n::transfer_drawer_hint(self.lang),
            &self.fmt_ui_section,
            RectF::new(
                card.left + Spacing::S12,
                card.top + Spacing::S8,
                card.right - Spacing::S12,
                card.top + 26.0,
            ),
            &b.text_muted,
        );

        let mut y = card.top + 32.0;
        for job in &vm.transfer_jobs {
            self.draw_text(
                ctx,
                &job.title,
                &self.fmt_ui_bold,
                RectF::new(card.left + Spacing::S12, y, card.right - 96.0, y + 20.0),
                &b.text_primary,
            );
            let speed = format!("{}/s", format_size(job.bytes_per_sec));
            self.draw_text_tnum(
                ctx,
                &speed,
                &self.fmt_tnum_right,
                RectF::new(card.right - 96.0, y, card.right - Spacing::S12, y + 20.0),
                &b.status_success,
            );
            self.draw_text(
                ctx,
                &job.subtitle,
                &self.fmt_ui_sm,
                RectF::new(
                    card.left + Spacing::S12,
                    y + 18.0,
                    card.right - Spacing::S12,
                    y + 34.0,
                ),
                &b.text_secondary,
            );
            let bar_bg = RectF::new(
                card.left + Spacing::S12,
                y + 38.0,
                card.right - Spacing::S12,
                y + 42.0,
            );
            fill_rr(ctx, bar_bg, Radii::PILL, &b.border_strong);
            let fill_w = (bar_bg.width() * job.progress.clamp(0.0, 1.0)).max(4.0);
            fill_rr(
                ctx,
                RectF::new(bar_bg.left, bar_bg.top, bar_bg.left + fill_w, bar_bg.bottom),
                Radii::PILL,
                &b.accent_primary,
            );
            y += 52.0;
        }
    }

    fn draw_context_menu(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        layout: &WindowLayout,
        vm: &ViewModel,
        hover: Option<HitTarget>,
    ) {
        let Some((menu_rect, item_rects)) =
            compute_context_menu_layout(layout.width, layout.height, vm)
        else {
            return;
        };
        let Some(menu) = &vm.context_menu else {
            return;
        };

        let shadow = RectF::new(
            menu_rect.left + 2.0,
            menu_rect.top + 4.0,
            menu_rect.right + 4.0,
            menu_rect.bottom + 6.0,
        );
        fill_rr(ctx, shadow, Radii::MD, &b.shadow_overlay);
        fill_rr(ctx, menu_rect, Radii::MD, &b.surface_elevated);
        stroke_rr(ctx, menu_rect, Radii::MD, &b.border_strong, 1.0);

        for (item, (cmd, rect)) in menu.items.iter().zip(item_rects) {
            if item.separator_before {
                draw_hline(
                    ctx,
                    menu_rect.left + 8.0,
                    menu_rect.right - 8.0,
                    rect.top - 4.5,
                    &b.border_subtle,
                );
            }
            if item.enabled && hover == Some(HitTarget::ContextMenuItem { command: cmd }) {
                fill_rr(ctx, rect, Radii::XS, &b.surface_hover);
            }
            let text_brush = if item.enabled {
                &b.text_primary
            } else {
                &b.text_muted
            };
            self.draw_text(
                ctx,
                i18n::context_menu_label(self.lang, cmd, &item.label),
                &self.fmt_ui,
                RectF::new(rect.left + 10.0, rect.top, rect.right - 96.0, rect.bottom),
                text_brush,
            );
            if !item.shortcut.is_empty() {
                self.draw_text(
                    ctx,
                    &item.shortcut,
                    &self.fmt_tnum_right,
                    RectF::new(rect.right - 96.0, rect.top, rect.right - 10.0, rect.bottom),
                    &b.text_muted,
                );
            }
        }
    }

    fn draw_icon_btn_bg(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        rect: RectF,
        hovered: bool,
        toggled: bool,
    ) {
        if toggled {
            fill_rr(ctx, rect, Radii::SM, &b.accent_subtle);
        } else if hovered {
            fill_rr(ctx, rect, Radii::SM, &b.surface_hover);
        }
    }

    fn draw_text(
        &self,
        ctx: &ID2D1DeviceContext,
        text: &str,
        format: &IDWriteTextFormat,
        rect: RectF,
        brush: &ID2D1SolidColorBrush,
    ) {
        if rect.width() <= 1.0 || rect.height() <= 1.0 || text.is_empty() {
            return;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: `wide` lives for the duration of `DrawText` inside an active D2D frame.
        unsafe {
            ctx.DrawText(
                &wide,
                format,
                &to_d2d_rect(rect),
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }

    /// Draws text with OpenType `tnum` (Tabular Figures) enabled via `IDWriteTextLayout`.
    fn draw_text_tnum(
        &self,
        ctx: &ID2D1DeviceContext,
        text: &str,
        format: &IDWriteTextFormat,
        rect: RectF,
        brush: &ID2D1SolidColorBrush,
    ) {
        if rect.width() <= 1.0 || rect.height() <= 1.0 || text.is_empty() {
            return;
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: Creates a bounded text layout and applies `typography_tnum` across the full range.
        let Ok(layout) = (unsafe {
            self.dwrite
                .CreateTextLayout(&wide, format, rect.width(), rect.height())
        }) else {
            self.draw_text(ctx, text, format, rect, brush);
            return;
        };
        let range = DWRITE_TEXT_RANGE {
            startPosition: 0,
            length: wide.len() as u32,
        };
        // SAFETY: `range` covers the exact UTF-16 buffer length.
        unsafe {
            let _ = layout.SetTypography(&self.typography_tnum, range);
            ctx.DrawTextLayout(
                D2D_POINT_2F {
                    x: rect.left,
                    y: rect.top,
                },
                &layout,
                brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }
}

impl ScenePainter {
    fn history_branch_brush<'a>(
        &self,
        b: &'a ThemeBrushes,
        index: usize,
    ) -> &'a ID2D1SolidColorBrush {
        match index % 5 {
            0 => &b.accent_primary,
            1 => &b.status_success,
            2 => &b.icon_media,
            3 => &b.status_warning,
            _ => &b.icon_archive,
        }
    }

    fn history_note_branch_index(&self, ui: &HistoryUiState, note_id: u64) -> usize {
        let Some(overview) = &ui.overview else {
            return 0;
        };
        overview
            .branches
            .iter()
            .position(|branch| ui.active_chain(branch.tip).contains(&note_id))
            .unwrap_or(0)
    }

    // Draw primitive: geometry, text, style, hover and enabled state are all orthogonal inputs.
    #[allow(clippy::too_many_arguments)]
    fn draw_history_button(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        rect: RectF,
        label: &str,
        primary: bool,
        hovered: bool,
        enabled: bool,
    ) {
        if primary {
            if enabled {
                fill_rr(ctx, rect, Radii::SM, &b.accent_primary);
                if hovered {
                    stroke_rr(ctx, rect, Radii::SM, &b.text_on_accent, 1.0);
                }
            } else {
                fill_rr(ctx, rect, Radii::SM, &b.surface_input);
                stroke_rr(ctx, rect, Radii::SM, &b.border_subtle, 1.0);
            }
        } else if enabled {
            fill_rr(
                ctx,
                rect,
                Radii::SM,
                if hovered {
                    &b.surface_hover
                } else {
                    &b.surface_canvas
                },
            );
            stroke_rr(ctx, rect, Radii::SM, &b.border_subtle, 1.0);
        } else {
            fill_rr(ctx, rect, Radii::SM, &b.surface_input);
        }
        let foreground = if !enabled {
            &b.text_muted
        } else if primary {
            &b.text_on_accent
        } else {
            &b.text_primary
        };
        self.draw_text(
            ctx,
            label,
            &self.fmt_ui_bold,
            RectF::new(
                rect.left + 4.0,
                rect.top + 1.0,
                rect.right - 4.0,
                rect.bottom - 1.0,
            ),
            foreground,
        );
    }

    /// Paints only the standalone assistant window content. It never paints the main
    /// window chrome and is called by the assistant's own D2D renderer.
    pub fn paint_assistant_window(
        &mut self,
        ctx: &ID2D1DeviceContext,
        width_dip: f32,
        height_dip: f32,
        vm: &ViewModel,
        hover: Option<AssistantHit>,
    ) -> Result<(), PaintError> {
        self.ensure_brushes(ctx, vm.theme)?;
        if let Some(b) = &self.brushes {
            // SAFETY: Called inside the assistant window's active Direct2D draw frame.
            unsafe {
                ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                let color = ThemeTokens::for_mode(vm.theme).colors.surface_backdrop;
                ctx.Clear(Some(&to_d2d_color(color)));
            }
            self.draw_assistant_sheet(
                ctx,
                b,
                width_dip,
                height_dip,
                vm,
                hover.map(HitTarget::Assistant),
            );
        }
        Ok(())
    }

    fn draw_assistant_sheet(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        width: f32,
        height: f32,
        vm: &ViewModel,
        hover: Option<HitTarget>,
    ) {
        let ui = &vm.dialog_assistant;
        let Some(sheet) = compute_assistant_sheet_layout(width, 0.0, height, vm) else {
            return;
        };
        fill_rr(ctx, sheet.bounds, Radii::MD, &b.surface_canvas);
        stroke_rr(ctx, sheet.bounds, Radii::MD, &b.border_strong, 1.0);
        self.draw_text(
            ctx,
            i18n::assistant_title(self.lang),
            &self.fmt_ui_title,
            sheet.title,
            &b.text_primary,
        );
        self.draw_text(
            ctx,
            i18n::assistant_subtitle(self.lang),
            &self.fmt_ui_sm,
            sheet.subtitle,
            &b.text_secondary,
        );
        if hover == Some(HitTarget::Assistant(AssistantHit::Close)) {
            fill_rr(ctx, sheet.close, Radii::XS, &b.surface_hover);
        }
        icons::draw_close_x(ctx, sheet.close, &b.text_secondary, 4.0);

        if hover == Some(HitTarget::Assistant(AssistantHit::ToggleEnabled)) {
            fill_rr(
                ctx,
                RectF::new(
                    sheet.toggle_check.left - 4.0,
                    sheet.toggle_check.top - 4.0,
                    sheet.toggle_label.right,
                    sheet.toggle_check.bottom + 4.0,
                ),
                Radii::XS,
                &b.surface_hover,
            );
        }
        fill_rr(ctx, sheet.toggle_check, Radii::XS, &b.surface_input);
        stroke_rr(ctx, sheet.toggle_check, Radii::XS, &b.border_strong, 1.0);
        if ui.enabled {
            fill_rr(ctx, sheet.toggle_check, Radii::XS, &b.accent_primary);
            icons::draw_check(ctx, sheet.toggle_check, &b.text_on_accent);
        }
        self.draw_text(
            ctx,
            i18n::assistant_enable_label(self.lang),
            &self.fmt_ui_bold,
            sheet.toggle_label,
            &b.text_primary,
        );
        if !ui.enabled {
            self.draw_text(
                ctx,
                i18n::assistant_disabled_help(self.lang),
                &self.fmt_wrap_sm,
                sheet.body,
                &b.text_secondary,
            );
            return;
        }

        for (tab, rect) in &sheet.tabs {
            let active = ui.tab == *tab;
            if active {
                fill_rr(ctx, *rect, Radii::SM, &b.surface_selected);
                stroke_rr(ctx, *rect, Radii::SM, &b.accent_primary, 1.0);
            } else if hover == Some(HitTarget::Assistant(AssistantHit::Tab(*tab))) {
                fill_rr(ctx, *rect, Radii::SM, &b.surface_hover);
            }
            self.draw_text(
                ctx,
                i18n::assistant_tab(self.lang, *tab),
                if active {
                    &self.fmt_ui_bold
                } else {
                    &self.fmt_ui
                },
                *rect,
                if active {
                    &b.text_primary
                } else {
                    &b.text_secondary
                },
            );
        }

        match ui.tab {
            AssistantTab::Places => {
                let open = ui
                    .attached
                    .as_ref()
                    .is_some_and(|d| d.kind == AssistantDialogKind::Open);
                let pending = ui.dialog_pending || ui.image_loading || ui.temp_creating;
                let label = if open {
                    match (self.lang, pending) {
                        (UiLang::Zh, true) => "处理中…",
                        (UiLang::En, true) => "Preparing…",
                        (UiLang::Zh, false) => "填入剪贴板图片    Ctrl+V",
                        (UiLang::En, false) => "Use clipboard image    Ctrl+V",
                    }
                } else if ui.attached.is_some() {
                    if self.lang.is_zh() {
                        "另存为 · 仅跳转目录"
                    } else {
                        "Save As · folders only"
                    }
                } else if ui.enumerating {
                    i18n::assistant_searching(self.lang)
                } else {
                    i18n::assistant_find_dialogs(self.lang)
                };
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.enumerate,
                    label,
                    matches!(
                        hover,
                        Some(HitTarget::Assistant(
                            AssistantHit::QuickImage | AssistantHit::EnumerateDialogs
                        ))
                    ),
                    open,
                    if ui.attached.is_some() {
                        open && !pending
                    } else {
                        !ui.enumerating
                    },
                );
                if ui.attached.is_some() {
                    self.draw_sheet_button(
                        (ctx, b),
                        sheet.detach,
                        i18n::assistant_detach(self.lang),
                        hover == Some(HitTarget::Assistant(AssistantHit::Detach)),
                        false,
                        true,
                    );
                }
                let dialog_line = if let Some(attached) = &ui.attached {
                    i18n::assistant_attached_line(self.lang, attached)
                } else if ui.enumerating {
                    i18n::assistant_searching(self.lang).to_owned()
                } else if ui.candidates.is_empty() {
                    i18n::assistant_no_dialogs(self.lang).to_owned()
                } else {
                    match self.lang {
                        UiLang::Zh => "选择下方的对话框".to_owned(),
                        UiLang::En => "Select a dialog below".to_owned(),
                    }
                };
                self.draw_text(
                    ctx,
                    &clip_cols(&dialog_line, (sheet.dialog_info.width() / 6.5) as usize),
                    &self.fmt_ui_sm,
                    sheet.dialog_info,
                    if ui.attached.is_some() {
                        &b.status_success
                    } else {
                        &b.text_secondary
                    },
                );
                for (index, rect) in &sheet.candidate_rows {
                    let Some(candidate) = ui.candidates.get(*index) else {
                        continue;
                    };
                    if hover == Some(HitTarget::Assistant(AssistantHit::DialogCandidate(*index))) {
                        fill_rr(ctx, *rect, Radii::XS, &b.surface_hover);
                    }
                    let line = match self.lang {
                        UiLang::Zh => format!(
                            "{} · {} ({}) · {}",
                            candidate.title,
                            if candidate.process_name.is_empty() {
                                "未知进程"
                            } else {
                                candidate.process_name.as_str()
                            },
                            candidate.pid,
                            i18n::assistant_dialog_kind(self.lang, candidate.kind)
                        ),
                        UiLang::En => format!(
                            "{} · {} ({}) · {}",
                            candidate.title,
                            if candidate.process_name.is_empty() {
                                "unknown process"
                            } else {
                                candidate.process_name.as_str()
                            },
                            candidate.pid,
                            i18n::assistant_dialog_kind(self.lang, candidate.kind)
                        ),
                    };
                    self.draw_text(ctx, &line, &self.fmt_ui_sm, *rect, &b.text_primary);
                }
                self.draw_text(
                    ctx,
                    i18n::assistant_places_title(self.lang),
                    &self.fmt_ui_sm,
                    sheet.places_title,
                    &b.text_secondary,
                );
                for (index, rect) in &sheet.place_rows {
                    let Some(place) = ui.places.get(*index) else {
                        continue;
                    };
                    if ui.selected_place == Some(*index) {
                        fill_rr(ctx, *rect, Radii::XS, &b.surface_selected);
                    } else if hover == Some(HitTarget::Assistant(AssistantHit::Place(*index))) {
                        fill_rr(ctx, *rect, Radii::XS, &b.surface_hover);
                    }
                    let pane_label = match (self.lang.is_zh(), place.pane) {
                        (true, PaneId::Left) => "左栏",
                        (true, PaneId::Right) => "右栏",
                        (false, PaneId::Left) => "Left",
                        (false, PaneId::Right) => "Right",
                    };
                    let line = format!("{pane_label}  ·  {}", place.path.as_canonical_string());
                    let mut label = *rect;
                    if ui.attached.is_some() {
                        label.right -= 80.0;
                        let jump = RectF::new(
                            rect.right - 74.0,
                            rect.top + 1.0,
                            rect.right,
                            rect.bottom - 1.0,
                        );
                        let over =
                            hover == Some(HitTarget::Assistant(AssistantHit::JumpToPlace(*index)));
                        if over {
                            fill_rr(ctx, jump, Radii::XS, &b.surface_selected);
                        }
                        self.draw_text(
                            ctx,
                            if self.lang.is_zh() {
                                "跳转"
                            } else {
                                "Go here"
                            },
                            &self.fmt_ui_center,
                            jump,
                            if pending {
                                &b.text_muted
                            } else {
                                &b.accent_primary
                            },
                        );
                    }
                    self.draw_text(
                        ctx,
                        &clip_cols(&line, (label.width() / 6.8) as usize),
                        &self.fmt_ui_sm,
                        label,
                        &b.text_primary,
                    );
                }
                let has_place = ui.selected_place.is_some();
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.load_place,
                    i18n::assistant_load_place(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::LoadPlace)),
                    false,
                    has_place && !ui.browse.loading,
                );
                let can_navigate = has_place && ui.attached.is_some() && !ui.dialog_pending;
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.navigate_place,
                    i18n::assistant_navigate_place(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::NavigateSelectedPlace)),
                    true,
                    can_navigate,
                );
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.copy_place,
                    i18n::assistant_copy_place(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::CopySelectedPlacePath)),
                    false,
                    has_place,
                );
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.load_recent,
                    i18n::assistant_load_recent(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::LoadRecent)),
                    false,
                    !ui.browse.loading,
                );

                let header_text = match (&ui.browse.path, ui.browse.is_recent) {
                    (Some(path), false) => format!(
                        "{}  {}",
                        i18n::assistant_browse_header(self.lang, false),
                        path
                    ),
                    (_, true) => i18n::assistant_browse_header(self.lang, true).to_owned(),
                    _ => i18n::assistant_browse_header(self.lang, false).to_owned(),
                };
                self.draw_text(
                    ctx,
                    &clip_cols(&header_text, (sheet.browse_header.width() / 7.0) as usize),
                    &self.fmt_ui_sm,
                    sheet.browse_header,
                    &b.text_secondary,
                );
                if ui.browse.loading {
                    self.draw_text(
                        ctx,
                        match self.lang {
                            UiLang::Zh => "正在只读列出文件…",
                            UiLang::En => "Listing files (read-only)…",
                        },
                        &self.fmt_ui_sm,
                        RectF::new(
                            sheet.browse_header.left,
                            sheet.browse_header.bottom + 4.0,
                            sheet.browse_header.right,
                            sheet.browse_header.bottom + 24.0,
                        ),
                        &b.accent_primary,
                    );
                } else if ui.browse.files.is_empty() {
                    self.draw_text(
                        ctx,
                        i18n::assistant_browse_empty(self.lang),
                        &self.fmt_wrap_sm,
                        RectF::new(
                            sheet.browse_header.left,
                            sheet.browse_header.bottom + 4.0,
                            sheet.body.right,
                            sheet.browse_header.bottom + 58.0,
                        ),
                        &b.text_secondary,
                    );
                }
                for (index, rect) in &sheet.browse_rows {
                    let Some(file) = ui.browse.files.get(*index) else {
                        continue;
                    };
                    if ui.browse.selected_file == Some(*index) {
                        fill_rr(ctx, *rect, Radii::XS, &b.surface_selected);
                    } else if hover == Some(HitTarget::Assistant(AssistantHit::BrowseFile(*index)))
                    {
                        fill_rr(ctx, *rect, Radii::XS, &b.surface_hover);
                    }
                    // The folder is already in the header. Repeating the full path
                    // on narrow rows would crowd out the name and size.
                    let wide = rect.width() >= 600.0;
                    let size_rect =
                        RectF::new(rect.right - 80.0, rect.top, rect.right - 4.0, rect.bottom);
                    let name_rect = RectF::new(
                        rect.left + 6.0,
                        rect.top,
                        if wide {
                            rect.left + rect.width() * 0.45
                        } else {
                            size_rect.left - 6.0
                        },
                        rect.bottom,
                    );
                    self.draw_text(
                        ctx,
                        &clip_cols(&file.name, (name_rect.width() / 7.2) as usize),
                        &self.fmt_ui_sm,
                        name_rect,
                        &b.text_primary,
                    );
                    if wide {
                        let path_rect = RectF::new(
                            name_rect.right + 6.0,
                            rect.top,
                            size_rect.left - 6.0,
                            rect.bottom,
                        );
                        self.draw_text(
                            ctx,
                            &clip_cols(&file.path, (path_rect.width() / 7.2) as usize),
                            &self.fmt_ui_sm,
                            path_rect,
                            &b.text_muted,
                        );
                    }
                    self.draw_text(
                        ctx,
                        &format_size(file.size),
                        &self.fmt_ui_sm,
                        size_rect,
                        &b.text_secondary,
                    );
                }
                let page_text = if ui.browse.files.is_empty() {
                    String::new()
                } else {
                    format!(
                        "{}/{}{}",
                        ui.browse.page + 1,
                        ui.browse.page_count(),
                        if ui.browse.truncated { " +" } else { "" }
                    )
                };
                self.draw_text(
                    ctx,
                    &clip_cols(&page_text, 80),
                    &self.fmt_ui_sm,
                    sheet.browse_page,
                    &b.text_secondary,
                );
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.browse_prev,
                    i18n::compare_prev_page(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::BrowsePrev)),
                    false,
                    ui.browse.page > 0,
                );
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.browse_next,
                    i18n::compare_next_page(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::BrowseNext)),
                    false,
                    ui.browse.page.saturating_add(1) < ui.browse.page_count(),
                );
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.add_staged,
                    i18n::assistant_add_staged(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::AddSelectedToStaging)),
                    true,
                    ui.browse.selected_file.is_some(),
                );
            }
            AssistantTab::Staging => {
                self.draw_text(
                    ctx,
                    i18n::assistant_staging_hint(self.lang),
                    &self.fmt_wrap_sm,
                    RectF::new(
                        sheet.body.left,
                        sheet.body.bottom - 64.0,
                        sheet.body.right,
                        sheet.body.bottom - 4.0,
                    ),
                    &b.text_secondary,
                );
                if ui.staging.is_empty() {
                    self.draw_text(
                        ctx,
                        i18n::assistant_staging_empty(self.lang),
                        &self.fmt_ui,
                        RectF::new(
                            sheet.body.left,
                            sheet.body.top + 4.0,
                            sheet.body.right,
                            sheet.body.top + 28.0,
                        ),
                        &b.text_secondary,
                    );
                }
                for (index, rect) in &sheet.staging_rows {
                    let Some(item) = ui.staging.get(*index) else {
                        continue;
                    };
                    if ui.selected_staged == Some(*index) {
                        fill_rr(ctx, *rect, Radii::XS, &b.surface_selected);
                    } else if hover == Some(HitTarget::Assistant(AssistantHit::Staged(*index))) {
                        fill_rr(ctx, *rect, Radii::XS, &b.surface_hover);
                    }
                    let state_label = match (self.lang.is_zh(), item.valid) {
                        (true, None) => "未检查",
                        (true, Some(true)) => "有效",
                        (true, Some(false)) => "失效",
                        (false, None) => "unchecked",
                        (false, Some(true)) => "valid",
                        (false, Some(false)) => "missing",
                    };
                    let clash = if item.name_clash {
                        if self.lang.is_zh() {
                            " · 同名"
                        } else {
                            " · same name"
                        }
                    } else {
                        ""
                    };
                    let line = format!(
                        "{} · {} · {}{} · {}",
                        item.name,
                        format_size(item.size),
                        state_label,
                        clash,
                        item.path
                    );
                    self.draw_text(
                        ctx,
                        &clip_cols(&line, (rect.width() / 6.5) as usize),
                        &self.fmt_ui_sm,
                        *rect,
                        if item.valid == Some(false) {
                            &b.status_danger
                        } else {
                            &b.text_primary
                        },
                    );
                }
                let has_selection = ui.selected_staged.is_some();
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.remove_staged,
                    i18n::assistant_remove_staged(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::RemoveStaged)),
                    false,
                    has_selection && !ui.staging.is_empty(),
                );
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.clear_staged,
                    i18n::assistant_clear_staged(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::ClearStaged)),
                    false,
                    !ui.staging.is_empty(),
                );
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.recheck_staged,
                    i18n::assistant_recheck_staged(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::RecheckStaged)),
                    false,
                    !ui.staging.is_empty() && !ui.staging_checking,
                );
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.drag_staged,
                    i18n::assistant_drag_staged(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::DragStaged)),
                    false,
                    !ui.staging.is_empty(),
                );
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.fill_staged,
                    i18n::assistant_fill_staged(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::FillSelectedStaged)),
                    false,
                    has_selection
                        && ui
                            .attached
                            .as_ref()
                            .is_some_and(|dialog| dialog.kind == AssistantDialogKind::Open),
                );
            }
            AssistantTab::Image => {
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.paste_image,
                    i18n::assistant_image_paste(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::PasteImage)),
                    true,
                    !ui.image_loading,
                );
                fill_rr(ctx, sheet.preview, Radii::SM, &b.surface_input);
                stroke_rr(ctx, sheet.preview, Radii::SM, &b.border_subtle, 1.0);
                if let Some(image) = &ui.image_preview {
                    let image = &image.preview;
                    let (width, height) = (image.width, image.height);
                    if width > 0
                        && height > 0
                        && width <= 640
                        && height <= 640
                        && image.bgra.len() == (width * height * 4) as usize
                    {
                        use windows::Win32::Graphics::Direct2D::Common::{
                            D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT, D2D_SIZE_U,
                        };
                        use windows::Win32::Graphics::Direct2D::{
                            D2D1_BITMAP_PROPERTIES1, D2D1_INTERPOLATION_MODE_LINEAR,
                        };
                        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
                        let props = D2D1_BITMAP_PROPERTIES1 {
                            pixelFormat: D2D1_PIXEL_FORMAT {
                                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                            },
                            dpiX: 96.0,
                            dpiY: 96.0,
                            ..Default::default()
                        };
                        let space = sheet.preview.inset(8.0, 8.0);
                        let scale =
                            (space.width() / width as f32).min(space.height() / height as f32);
                        let left = space.left + (space.width() - scale * width as f32) * 0.5;
                        let top = space.top + (space.height() - scale * height as f32) * 0.5;
                        let dest = to_d2d_rect(RectF::new(
                            left,
                            top,
                            left + width as f32 * scale,
                            top + height as f32 * scale,
                        ));
                        // SAFETY: dimensions and byte count were checked above. Direct2D
                        // copies from this immutable buffer during the draw call.
                        unsafe {
                            if let Ok(bitmap) = ctx.CreateBitmap(
                                D2D_SIZE_U { width, height },
                                Some(image.bgra.as_ptr().cast()),
                                width * 4,
                                &props,
                            ) {
                                ctx.DrawBitmap(
                                    &bitmap,
                                    Some(&dest),
                                    1.0,
                                    D2D1_INTERPOLATION_MODE_LINEAR,
                                    None,
                                    None,
                                );
                            }
                        }
                    }
                } else {
                    self.draw_text(
                        ctx,
                        if ui.image_loading {
                            match self.lang {
                                UiLang::Zh => "正在解码并限制图片尺寸…",
                                UiLang::En => "Decoding within the image limits…",
                            }
                        } else {
                            i18n::assistant_image_empty(self.lang)
                        },
                        &self.fmt_wrap_sm,
                        sheet.preview.inset(12.0, 12.0),
                        &b.text_secondary,
                    );
                }
                if let Some(image) = &ui.image_preview {
                    let info = match self.lang {
                        UiLang::Zh => format!(
                            "{} × {} px  ·  PNG {} 字节",
                            image.width, image.height, image.png_len
                        ),
                        UiLang::En => format!(
                            "{} × {} px  ·  PNG {} bytes",
                            image.width, image.height, image.png_len
                        ),
                    };
                    let info = format!("{info}\n{}", i18n::assistant_image_note(self.lang));
                    self.draw_text(
                        ctx,
                        &info,
                        &self.fmt_wrap_sm,
                        sheet.image_info,
                        &b.text_primary,
                    );
                }
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.generate_png,
                    i18n::assistant_generate_png(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::GenerateTempPng)),
                    true,
                    ui.image_preview.is_some() && !ui.temp_creating,
                );
                let temp_line = if let Some(temp) = &ui.temp_png {
                    temp.name.clone()
                } else if ui.temp_creating {
                    match self.lang {
                        UiLang::Zh => "正在写入唯一命名的临时 PNG…".to_owned(),
                        UiLang::En => "Writing a uniquely named temporary PNG…".to_owned(),
                    }
                } else {
                    i18n::assistant_temp_missing(self.lang).to_owned()
                };
                self.draw_text(
                    ctx,
                    &clip_cols(&temp_line, 41),
                    &self.fmt_ui_sm,
                    sheet.temp_info,
                    if ui.temp_png.is_some() {
                        &b.status_success
                    } else {
                        &b.text_secondary
                    },
                );
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.drag_temp,
                    i18n::assistant_drag_temp(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::DragTempPng)),
                    false,
                    ui.temp_png.is_some(),
                );
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.use_temp,
                    i18n::assistant_use_temp(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::UseTempPng)),
                    false,
                    ui.temp_png.is_some()
                        && ui
                            .attached
                            .as_ref()
                            .is_some_and(|dialog| dialog.kind == AssistantDialogKind::Open),
                );
                self.draw_sheet_button(
                    (ctx, b),
                    sheet.discard_image,
                    i18n::assistant_discard_image(self.lang),
                    hover == Some(HitTarget::Assistant(AssistantHit::DiscardImage)),
                    false,
                    ui.image_preview.is_some() || ui.temp_png.is_some(),
                );
            }
        }

        let (footer_text, footer_brush) = if let Some(error) = &ui.error {
            let msg = if self.lang.is_zh() && error.contains("clipboard has no image") {
                "剪贴板里没有图片，请先截图或复制图片。".to_owned()
            } else if self.lang.is_zh() && error.to_ascii_lowercase().contains("address bar") {
                "无法访问地址栏，请复制目录路径后手动粘贴。".to_owned()
            } else {
                error.clone()
            };
            (msg, &b.status_danger)
        } else if let Some(notice) = &ui.notice {
            if notice == "Please confirm Open/Save yourself." {
                (
                    if self.lang.is_zh() {
                        "操作完成，请在原对话框确认。"
                    } else {
                        "Ready. Confirm in the file dialog."
                    }
                    .to_owned(),
                    &b.status_success,
                )
            } else if self.lang.is_zh() && notice.contains("dialog closed") {
                ("原对话框已关闭，请重新连接。".to_owned(), &b.status_warning)
            } else {
                (notice.clone(), &b.status_warning)
            }
        } else if ui.attaching {
            (
                match self.lang {
                    UiLang::Zh => "正在验证并连接所选对话框…".to_owned(),
                    UiLang::En => "Validating and attaching the selected dialog…".to_owned(),
                },
                &b.accent_primary,
            )
        } else if ui.dialog_pending {
            (
                match self.lang {
                    UiLang::Zh => "正在应用；不会点击打开、保存或发送。".to_owned(),
                    UiLang::En => "Applying; Open, Save and Send are never clicked.".to_owned(),
                },
                &b.accent_primary,
            )
        } else if let Some(error) = &ui.browse.error {
            (error.clone(), &b.status_danger)
        } else if ui.staging_checking {
            (
                match self.lang {
                    UiLang::Zh => "正在重新检查暂存路径…".to_owned(),
                    UiLang::En => "Rechecking staged paths…".to_owned(),
                },
                &b.accent_primary,
            )
        } else if ui.tab == AssistantTab::Image {
            (
                i18n::assistant_temp_note(self.lang).to_owned(),
                &b.text_secondary,
            )
        } else {
            (
                i18n::assistant_action_confirm_note(self.lang).to_owned(),
                &b.text_secondary,
            )
        };
        self.draw_text(
            ctx,
            &clip_cols(&footer_text, (sheet.footer.width() / 6.5) as usize),
            &self.fmt_ui_sm,
            sheet.footer,
            footer_brush,
        );
    }

    fn draw_sheet_button(
        &self,
        (ctx, b): (&ID2D1DeviceContext, &ThemeBrushes),
        rect: RectF,
        label: &str,
        hovered: bool,
        primary: bool,
        enabled: bool,
    ) {
        if primary && enabled {
            fill_rr(ctx, rect, Radii::SM, &b.accent_primary);
        } else {
            if hovered && enabled {
                fill_rr(ctx, rect, Radii::SM, &b.surface_hover);
            }
            stroke_rr(ctx, rect, Radii::SM, &b.border_subtle, 1.0);
        }
        let fg = if !enabled {
            &b.text_muted
        } else if primary {
            &b.text_on_accent
        } else {
            &b.text_primary
        };
        self.draw_text(ctx, label, &self.fmt_ui_center, rect, fg);
    }

    fn draw_compare_sheet(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        layout: &WindowLayout,
        vm: &ViewModel,
        hover: Option<HitTarget>,
    ) {
        let Some(ui) = vm.compare.as_ref() else {
            return;
        };
        let Some(sheet) = compute_compare_sheet_layout(
            layout.width,
            layout.height,
            layout.toolbar.bounds.bottom,
            layout.status_bar.bounds.top,
            vm,
        ) else {
            return;
        };
        fill_rr(ctx, sheet.bounds, Radii::MD, &b.surface_canvas);
        stroke_rr(ctx, sheet.bounds, Radii::MD, &b.border_strong, 1.0);
        self.draw_text(
            ctx,
            i18n::compare_title(self.lang),
            &self.fmt_ui_title,
            sheet.title,
            &b.text_primary,
        );
        self.draw_text(
            ctx,
            i18n::compare_subtitle(self.lang),
            &self.fmt_ui_sm,
            sheet.subtitle,
            &b.text_secondary,
        );
        if hover == Some(HitTarget::Compare(CompareHit::Close)) {
            fill_rr(ctx, sheet.close, Radii::XS, &b.surface_hover);
        }
        icons::draw_close_x(ctx, sheet.close, &b.text_secondary, 4.0);

        let (source_label, target_label) = match (self.lang.is_zh(), ui.source_pane) {
            (true, PaneId::Left) => ("源 · 左栏", "目标 · 右栏"),
            (true, PaneId::Right) => ("源 · 右栏", "目标 · 左栏"),
            (false, PaneId::Left) => ("SOURCE · LEFT", "TARGET · RIGHT"),
            (false, PaneId::Right) => ("SOURCE · RIGHT", "TARGET · LEFT"),
        };
        for (rect, label, path) in [
            (sheet.source_box, source_label, ui.source_root.as_str()),
            (sheet.target_box, target_label, ui.target_root.as_str()),
        ] {
            fill_rr(ctx, rect, Radii::SM, &b.surface_input);
            stroke_rr(ctx, rect, Radii::SM, &b.border_subtle, 1.0);
            let label_rect = RectF::new(
                rect.left + 10.0,
                rect.top + 4.0,
                rect.right - 10.0,
                rect.top + 18.0,
            );
            let path_rect = RectF::new(
                rect.left + 10.0,
                rect.top + 18.0,
                rect.right - 10.0,
                rect.bottom - 4.0,
            );
            self.draw_text(ctx, label, &self.fmt_ui_sm, label_rect, &b.text_muted);
            self.draw_text(ctx, path, &self.fmt_ui, path_rect, &b.text_primary);
        }
        icons::draw_arrow_right(ctx, sheet.arrow, &b.accent_primary);
        if hover == Some(HitTarget::Compare(CompareHit::Swap)) {
            fill_rr(ctx, sheet.swap, Radii::SM, &b.surface_hover);
        }
        stroke_rr(ctx, sheet.swap, Radii::SM, &b.border_subtle, 1.0);
        icons::draw_swap(ctx, sheet.swap, &b.text_primary);
        self.draw_text(
            ctx,
            i18n::compare_question(self.lang, ui.source_pane == PaneId::Left),
            &self.fmt_ui_bold,
            sheet.question,
            &b.text_primary,
        );

        let busy = ui.phase.is_busy();
        let scan_enabled = !busy && ui.phase != ComparePhase::Blocked;
        let scan_label = if ui.result.is_some() {
            i18n::compare_scan_again_button(self.lang)
        } else {
            i18n::compare_scan_button(self.lang)
        };
        self.draw_sheet_button(
            (ctx, b),
            sheet.scan,
            scan_label,
            hover == Some(HitTarget::Compare(CompareHit::Scan)),
            true,
            scan_enabled,
        );
        if let Some(cancel) = sheet.cancel_scan {
            self.draw_sheet_button(
                (ctx, b),
                cancel,
                i18n::compare_cancel_button(self.lang),
                hover == Some(HitTarget::Compare(CompareHit::CancelScan)),
                false,
                true,
            );
        }
        if hover == Some(HitTarget::Compare(CompareHit::ToggleUnmatched)) {
            fill_rr(ctx, sheet.filter_toggle, Radii::XS, &b.surface_hover);
        }
        let check = RectF::new(
            sheet.filter_toggle.left + 4.0,
            sheet.filter_toggle.top + 7.0,
            sheet.filter_toggle.left + 20.0,
            sheet.filter_toggle.top + 23.0,
        );
        fill_rr(ctx, check, Radii::XS, &b.surface_input);
        stroke_rr(ctx, check, Radii::XS, &b.border_strong, 1.0);
        if ui.filter_unmatched {
            fill_rr(ctx, check, Radii::XS, &b.accent_primary);
            icons::draw_check(ctx, check, &b.text_on_accent);
        }
        self.draw_text(
            ctx,
            i18n::compare_filter_unmatched(self.lang),
            &self.fmt_ui,
            RectF::new(
                check.right + 6.0,
                sheet.filter_toggle.top,
                sheet.filter_toggle.right,
                sheet.filter_toggle.bottom,
            ),
            &b.text_primary,
        );

        if let (Some(stage), true) = (ui.progress.stage, busy) {
            self.draw_text(
                ctx,
                &i18n::compare_progress_line(self.lang, stage, ui.progress.entries),
                &self.fmt_ui_sm,
                sheet.status,
                &b.accent_primary,
            );
        } else if let Some(result) = &ui.result {
            self.draw_text(
                ctx,
                &i18n::compare_counts_line(self.lang, &result.counts),
                &self.fmt_ui_sm,
                sheet.status,
                if result.counts.total > result.counts.matched() {
                    &b.status_warning
                } else {
                    &b.status_success
                },
            );
        }

        for (category, rect) in &sheet.category_tabs {
            let selected = ui.category == *category;
            let hovered = hover == Some(HitTarget::Compare(CompareHit::Category(*category)));
            if selected {
                fill_rr(ctx, *rect, Radii::SM, &b.surface_selected);
                stroke_rr(ctx, *rect, Radii::SM, &b.accent_primary, 1.0);
            } else if hovered {
                fill_rr(ctx, *rect, Radii::SM, &b.surface_hover);
            }
            let label = match category {
                Some(category) => i18n::compare_category(self.lang, *category).to_owned(),
                None => i18n::compare_all_tab(self.lang).to_owned(),
            };
            self.draw_text(
                ctx,
                &label,
                if selected {
                    &self.fmt_ui_bold
                } else {
                    &self.fmt_ui
                },
                *rect,
                if selected {
                    &b.text_primary
                } else {
                    &b.text_secondary
                },
            );
        }

        if sheet.rows.is_empty() {
            let placeholder = if ui.result.is_some() {
                match self.lang {
                    UiLang::Zh => "当前筛选下没有条目".to_owned(),
                    UiLang::En => "No rows match the current filter".to_owned(),
                }
            } else if ui.phase == ComparePhase::Blocked {
                ui.block_reason
                    .map(|reason| i18n::compare_block_reason(self.lang, reason).to_owned())
                    .unwrap_or_default()
            } else {
                i18n::compare_phase_label(self.lang, ui.phase).to_owned()
            };
            self.draw_text(
                ctx,
                &placeholder,
                &self.fmt_ui,
                sheet.empty_text,
                &b.text_secondary,
            );
        }
        for (index, rect) in &sheet.rows {
            let Some(row) = ui
                .result
                .as_ref()
                .and_then(|result| result.rows.get(*index))
            else {
                continue;
            };
            if ui.selected_row == Some(*index) {
                fill_rr(ctx, *rect, Radii::XS, &b.surface_selected);
            } else if hover == Some(HitTarget::Compare(CompareHit::Row(*index))) {
                fill_rr(ctx, *rect, Radii::XS, &b.surface_hover);
            }
            let left_rect = RectF::new(
                rect.left + 8.0,
                rect.top,
                rect.left + rect.width() * 0.45,
                rect.bottom,
            );
            let right_rect = RectF::new(
                left_rect.right + 6.0,
                rect.top,
                rect.right - 108.0,
                rect.bottom,
            );
            let cat_rect = RectF::new(rect.right - 104.0, rect.top, rect.right - 6.0, rect.bottom);
            self.draw_text(ctx, &row.path, &self.fmt_ui_sm, left_rect, &b.text_primary);
            let end = row
                .target
                .as_deref()
                .map(str::to_owned)
                .unwrap_or_else(|| "—".to_owned());
            let end = if row.other_match_count > 0 && row.target.is_some() {
                format!("{end} (+{})", row.other_match_count)
            } else {
                end
            };
            self.draw_text(ctx, &end, &self.fmt_ui_sm, right_rect, &b.text_secondary);
            let (brush, label) = match row.category {
                CompareCategory::Same => (
                    &b.status_success,
                    i18n::compare_category(self.lang, row.category),
                ),
                CompareCategory::Relocated => (
                    &b.accent_primary,
                    i18n::compare_category(self.lang, row.category),
                ),
                CompareCategory::Different => (
                    &b.status_warning,
                    i18n::compare_category(self.lang, row.category),
                ),
                CompareCategory::Missing => (
                    &b.status_danger,
                    i18n::compare_category(self.lang, row.category),
                ),
                CompareCategory::Unknown => (
                    &b.text_muted,
                    i18n::compare_category(self.lang, row.category),
                ),
            };
            self.draw_text(ctx, label, &self.fmt_ui_sm, cat_rect, brush);
        }

        let page_label = match self.lang {
            UiLang::Zh => format!(
                "第 {}/{} 页 · 共 {} 条",
                ui.page.saturating_add(1),
                ui.page_count(),
                ui.filtered_rows().len()
            ),
            UiLang::En => format!(
                "Page {}/{} · {} rows",
                ui.page.saturating_add(1),
                ui.page_count(),
                ui.filtered_rows().len()
            ),
        };
        self.draw_text(
            ctx,
            &page_label,
            &self.fmt_ui_sm,
            sheet.page_label,
            &b.text_secondary,
        );
        self.draw_sheet_button(
            (ctx, b),
            sheet.prev_page,
            i18n::compare_prev_page(self.lang),
            hover == Some(HitTarget::Compare(CompareHit::PrevPage)),
            false,
            ui.page > 0,
        );
        self.draw_sheet_button(
            (ctx, b),
            sheet.next_page,
            i18n::compare_next_page(self.lang),
            hover == Some(HitTarget::Compare(CompareHit::NextPage)),
            false,
            ui.page.saturating_add(1) < ui.page_count(),
        );

        let detail_right = sheet.locate_source.left - 8.0;
        if let Some(row) = ui.selected() {
            let detail = match self.lang {
                UiLang::Zh => format!(
                    "{} · 源 {} · 目标 {}",
                    i18n::compare_category(self.lang, row.category),
                    row.path,
                    row.target.as_deref().unwrap_or("—")
                ),
                UiLang::En => format!(
                    "{} · source {} · target {}",
                    i18n::compare_category(self.lang, row.category),
                    row.path,
                    row.target.as_deref().unwrap_or("—")
                ),
            };
            self.draw_text(
                ctx,
                &detail,
                &self.fmt_ui_sm,
                RectF::new(
                    sheet.detail.left,
                    sheet.detail.top + 6.0,
                    detail_right,
                    sheet.detail.bottom,
                ),
                &b.text_primary,
            );
            if let Some(unknown) = row.unknown {
                self.draw_text(
                    ctx,
                    i18n::compare_unknown_note(self.lang, unknown),
                    &self.fmt_ui_sm,
                    RectF::new(
                        sheet.detail.left,
                        sheet.detail.top + 22.0,
                        detail_right,
                        sheet.detail.bottom,
                    ),
                    &b.text_secondary,
                );
            } else if row.same_identity {
                self.draw_text(
                    ctx,
                    i18n::compare_same_identity_note(self.lang),
                    &self.fmt_ui_sm,
                    RectF::new(
                        sheet.detail.left,
                        sheet.detail.top + 22.0,
                        detail_right,
                        sheet.detail.bottom,
                    ),
                    &b.status_warning,
                );
            }
            self.draw_sheet_button(
                (ctx, b),
                sheet.locate_source,
                i18n::compare_locate_source_button(self.lang),
                hover == Some(HitTarget::Compare(CompareHit::LocateSource)),
                false,
                true,
            );
            self.draw_sheet_button(
                (ctx, b),
                sheet.locate_target,
                i18n::compare_locate_target_button(self.lang),
                hover == Some(HitTarget::Compare(CompareHit::LocateTarget)),
                false,
                row.target.is_some(),
            );
        } else {
            let detail = i18n::compare_no_cleanup_warning(self.lang).to_owned();
            self.draw_text(
                ctx,
                &detail,
                &self.fmt_ui_sm,
                RectF::new(
                    sheet.detail.left,
                    sheet.detail.top + 6.0,
                    sheet.detail.right,
                    sheet.detail.bottom,
                ),
                &b.status_warning,
            );
            if let Some(result) = &ui.result {
                if !result.shared_targets.is_empty() {
                    self.draw_text(
                        ctx,
                        &i18n::compare_shared_warning(self.lang, result.shared_targets.len()),
                        &self.fmt_ui_sm,
                        RectF::new(
                            sheet.detail.left,
                            sheet.detail.top + 22.0,
                            sheet.detail.right,
                            sheet.detail.bottom,
                        ),
                        &b.status_warning,
                    );
                }
            }
        }

        fill_rr(ctx, sheet.plan_box, Radii::SM, &b.surface_elevated);
        stroke_rr(ctx, sheet.plan_box, Radii::SM, &b.border_subtle, 1.0);
        fill_rr(ctx, sheet.output_field, Radii::XS, &b.surface_input);
        stroke_rr(ctx, sheet.output_field, Radii::XS, &b.border_subtle, 1.0);
        let output_text = if ui.output_path.is_empty() {
            i18n::compare_output_hint(self.lang).to_owned()
        } else {
            format!("{}|", ui.output_path)
        };
        self.draw_text(
            ctx,
            &output_text,
            &self.fmt_ui_sm,
            sheet.output_field,
            if ui.output_path.is_empty() {
                &b.text_muted
            } else {
                &b.text_primary
            },
        );
        let plan_enabled = ui.result.is_some()
            && !busy
            && !matches!(ui.phase, ComparePhase::Blocked | ComparePhase::Scanning);
        self.draw_sheet_button(
            (ctx, b),
            sheet.plan_button,
            i18n::compare_plan_button(self.lang),
            hover == Some(HitTarget::Compare(CompareHit::PlanStart)),
            false,
            plan_enabled,
        );

        let mut lines: Vec<String> = Vec::new();
        if let Some(plan) = &ui.plan {
            lines.push(i18n::compare_plan_summary(self.lang, plan));
            let detail_lines = ui.plan_detail_len();
            let page_suffix = if detail_lines == 0 {
                String::new()
            } else {
                match self.lang {
                    UiLang::Zh => format!(
                        " · 详情 {}/{}（PageUp/PageDown）",
                        ui.plan_page.saturating_add(1),
                        ui.plan_detail_page_count()
                    ),
                    UiLang::En => format!(
                        " · details {}/{} (PageUp/PageDown)",
                        ui.plan_page.saturating_add(1),
                        ui.plan_detail_page_count()
                    ),
                }
            };
            lines.push(format!(
                "{}{}",
                i18n::compare_conflict_summary(self.lang, plan),
                page_suffix
            ));
            let visible_conflicts: Vec<&core_state::ComparePlanConflictView> = plan
                .conflicts
                .iter()
                .filter(|conflict| conflict.kind != ComparePlanConflictKind::Identical)
                .collect();
            let start = ui
                .plan_page
                .min(ui.plan_detail_page_count().saturating_sub(1))
                .saturating_mul(COMPARE_PLAN_PAGE_SIZE);
            for offset in 0..COMPARE_PLAN_PAGE_SIZE {
                let index = start + offset;
                if let Some(rename) = plan.renamed.get(index) {
                    lines.push(i18n::compare_rename_line(self.lang, rename));
                } else if let Some(conflict) =
                    visible_conflicts.get(index.saturating_sub(plan.renamed.len()))
                {
                    lines.push(i18n::compare_conflict_line(self.lang, conflict));
                }
            }
        } else {
            lines.push(i18n::compare_metadata_warning(self.lang).to_owned());
            if let Some(result) = &ui.result {
                if !result.shared_targets.is_empty() {
                    lines.push(i18n::compare_shared_warning(
                        self.lang,
                        result.shared_targets.len(),
                    ));
                }
            }
        }
        let visible_plan_lines = (sheet.plan_text.height() / 16.0).floor() as usize;
        for (index, line) in lines.iter().take(6.min(visible_plan_lines)).enumerate() {
            let top = sheet.plan_text.top + index as f32 * 16.0;
            self.draw_text(
                ctx,
                &clip_cols(line, 170),
                &self.fmt_ui_sm,
                RectF::new(sheet.plan_text.left, top, sheet.plan_text.right, top + 16.0),
                if index == 0 {
                    &b.text_secondary
                } else {
                    &b.text_muted
                },
            );
        }

        if ui.phase == ComparePhase::PlanReady {
            self.draw_sheet_button(
                (ctx, b),
                sheet.plan_confirm,
                i18n::compare_confirm_button(self.lang),
                hover == Some(HitTarget::Compare(CompareHit::ConfirmMerge)),
                true,
                true,
            );
        }
        if ui.phase == ComparePhase::Planning {
            self.draw_sheet_button(
                (ctx, b),
                sheet.plan_cancel,
                i18n::compare_cancel_plan_button(self.lang),
                hover == Some(HitTarget::Compare(CompareHit::CancelPlan)),
                false,
                true,
            );
        } else if matches!(
            ui.phase,
            ComparePhase::Merging | ComparePhase::MergeCancelling
        ) {
            self.draw_sheet_button(
                (ctx, b),
                sheet.plan_cancel,
                i18n::compare_cancel_merge_button(self.lang),
                hover == Some(HitTarget::Compare(CompareHit::CancelMerge)),
                false,
                ui.phase == ComparePhase::Merging,
            );
        }

        let (footer, footer_brush) = if let Some(error) = &ui.error {
            (error.clone(), &b.status_danger)
        } else if let Some(note) = &ui.notice {
            (note.clone(), &b.status_warning)
        } else if ui.phase == ComparePhase::Merging && ui.plan.is_some() {
            let total = ui.plan.as_ref().map(|plan| plan.bytes).unwrap_or(0);
            (
                i18n::compare_merge_progress(self.lang, ui.merge_bytes, total),
                &b.accent_primary,
            )
        } else if let (Some(stage), true) = (ui.progress.stage, busy) {
            (
                i18n::compare_progress_line(self.lang, stage, ui.progress.entries),
                &b.accent_primary,
            )
        } else if let Some(reason) = ui.block_reason {
            (
                i18n::compare_block_reason(self.lang, reason).to_owned(),
                &b.status_danger,
            )
        } else if ui.phase == ComparePhase::Merged {
            (
                i18n::compare_phase_label(self.lang, ui.phase).to_owned(),
                &b.status_success,
            )
        } else {
            (
                i18n::compare_phase_label(self.lang, ui.phase).to_owned(),
                &b.text_secondary,
            )
        };
        self.draw_text(
            ctx,
            &clip_cols(&footer, 220),
            &self.fmt_ui_sm,
            sheet.footer_status,
            footer_brush,
        );
    }

    fn draw_history_sheet(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        layout: &WindowLayout,
        vm: &ViewModel,
        hover: Option<HitTarget>,
    ) {
        let Some(ui) = vm.history.as_ref() else {
            return;
        };
        let Some(sheet) = compute_history_sheet_layout(
            layout.width,
            layout.height,
            layout.toolbar.bounds.bottom,
            layout.status_bar.bounds.top,
            vm,
        ) else {
            return;
        };
        let sheet_shadow = RectF::new(
            sheet.bounds.left + 3.0,
            sheet.bounds.top + 6.0,
            sheet.bounds.right + 3.0,
            sheet.bounds.bottom + 8.0,
        );
        fill_rr(ctx, sheet_shadow, Radii::MD, &b.shadow_overlay);
        fill_rr(ctx, sheet.bounds, Radii::MD, &b.surface_canvas);
        stroke_rr(ctx, sheet.bounds, Radii::MD, &b.border_strong, 1.0);

        self.draw_text(
            ctx,
            i18n::history_title(self.lang),
            &self.fmt_ui_title,
            sheet.title_rect,
            &b.text_primary,
        );
        let subtitle = if let Some(git) = &ui.git {
            i18n::history_git_status_line(
                self.lang,
                git,
                git.recent
                    .first()
                    .map(|commit| commit.summary.as_str())
                    .unwrap_or(""),
            )
        } else if let Some(error) = &ui.git_error {
            i18n::history_git_error_line(self.lang, error)
        } else {
            i18n::history_subtitle(self.lang).to_owned()
        };
        self.draw_text(
            ctx,
            &clip_cols(&subtitle, 112),
            &self.fmt_ui_sm,
            sheet.subtitle_rect,
            &b.text_secondary,
        );
        if let Some(overview) = &ui.overview {
            let used = format_size(overview.storage.total_disk_bytes);
            let saved = format_size(overview.storage.saved_bytes);
            self.draw_text_tnum(
                ctx,
                &i18n::history_storage_line(self.lang, &used, &saved),
                &self.fmt_tnum_right,
                sheet.storage_rect,
                &b.text_secondary,
            );
        }
        if hover == Some(HitTarget::HistoryClose) {
            fill_rr(ctx, sheet.close_btn, Radii::XS, &b.surface_hover);
        }
        icons::draw_close_x(ctx, sheet.close_btn, &b.text_secondary, 4.0);

        for (mode, rect) in &sheet.mode_tabs {
            let active = ui.mode == *mode;
            let is_hover = hover == Some(HitTarget::HistoryModeTab { mode: *mode });
            if active {
                fill_rr(ctx, *rect, Radii::SM, &b.surface_selected);
                stroke_rr(ctx, *rect, Radii::SM, &b.accent_primary, 1.0);
            } else if is_hover {
                fill_rr(ctx, *rect, Radii::SM, &b.surface_hover);
            }
            self.draw_text(
                ctx,
                i18n::history_mode(self.lang, *mode),
                if active {
                    &self.fmt_ui_bold
                } else {
                    &self.fmt_ui
                },
                RectF::new(
                    rect.left + 4.0,
                    rect.top + 1.0,
                    rect.right - 4.0,
                    rect.bottom - 1.0,
                ),
                if active {
                    &b.accent_primary
                } else {
                    &b.text_secondary
                },
            );
        }

        let busy = ui.busy.is_some();
        if let Some(git_btn) = sheet.git_btn {
            self.draw_history_button(
                ctx,
                b,
                git_btn,
                i18n::history_git_actions_button(self.lang),
                false,
                hover == Some(HitTarget::HistoryOpenGitActions),
                !busy,
            );
        }
        self.draw_history_button(
            ctx,
            b,
            sheet.gc_btn,
            i18n::history_cleanup(self.lang),
            false,
            hover == Some(HitTarget::HistoryRequestGc),
            !busy,
        );
        self.draw_history_button(
            ctx,
            b,
            sheet.create_btn,
            i18n::history_create_point(self.lang),
            true,
            hover == Some(HitTarget::HistoryCreatePoint),
            !busy,
        );

        let footer_line = RectF::new(
            sheet.footer.left,
            sheet.footer.top,
            sheet.footer.right,
            sheet.footer.top + 1.0,
        );
        fill_rect(ctx, footer_line, &b.border_subtle);
        self.draw_text(
            ctx,
            i18n::history_footer_tip(self.lang),
            &self.fmt_ui_sm,
            RectF::new(
                sheet.footer.left,
                sheet.footer.top + 2.0,
                sheet.footer.left + sheet.footer.width() * 0.68,
                sheet.footer.bottom,
            ),
            &b.text_muted,
        );
        if let Some(branch) = ui.current_branch() {
            let name = crate::history_layout::branch_display_name(self.lang, branch, None);
            self.draw_text(
                ctx,
                &i18n::history_branch_focus(self.lang, &name),
                &self.fmt_ui_bold,
                RectF::new(
                    sheet.footer.left + sheet.footer.width() * 0.62,
                    sheet.footer.top + 2.0,
                    sheet.footer.right,
                    sheet.footer.bottom,
                ),
                &b.text_secondary,
            );
        }

        match &sheet.mode_layout {
            crate::history_layout::HistoryModeLayout::Timeline(timeline) => {
                self.draw_history_timeline(ctx, b, timeline, ui, hover);
            }
            crate::history_layout::HistoryModeLayout::Branches(graph) => {
                self.draw_history_graph(ctx, b, graph, ui, hover);
            }
            crate::history_layout::HistoryModeLayout::Compare(compare) => {
                self.draw_history_compare(ctx, b, compare, ui, hover);
            }
        }

        if let Some(dialog) = &sheet.dialog {
            self.draw_history_dialog(ctx, b, &sheet, dialog, ui, hover);
        }
        if ui.tutorial.is_none() {
            self.draw_history_button(
                ctx,
                b,
                sheet.tutorial_btn,
                i18n::history_tutorial_open(self.lang),
                false,
                hover == Some(HitTarget::HistoryTutorialOpen),
                !busy,
            );
        }
        if let Some(tutorial) = &sheet.tutorial {
            self.draw_history_tutorial(ctx, b, tutorial, ui, hover);
        }
    }

    fn draw_history_tutorial(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        tutorial: &crate::history_layout::HistoryTutorialLayout,
        ui: &HistoryUiState,
        hover: Option<HitTarget>,
    ) {
        let Some(state) = ui.tutorial.as_ref() else {
            return;
        };
        fill_rr(ctx, tutorial.card, Radii::MD, &b.surface_elevated);
        stroke_rr(ctx, tutorial.card, Radii::MD, &b.border_strong, 1.0);
        let left = tutorial.card.left + 24.0;
        let right = tutorial.card.right - 24.0;
        self.draw_text(
            ctx,
            i18n::history_tutorial_title(self.lang),
            &self.fmt_ui_title,
            RectF::new(
                left,
                tutorial.card.top + 16.0,
                right - 104.0,
                tutorial.card.top + 46.0,
            ),
            &b.text_primary,
        );
        self.draw_text(
            ctx,
            &i18n::history_tutorial_progress(self.lang, state.step.index(), state.completed),
            &self.fmt_ui_sm,
            tutorial.progress_rect,
            &b.accent_primary,
        );
        self.draw_text(
            ctx,
            i18n::history_tutorial_note(self.lang),
            &self.fmt_wrap_sm,
            RectF::new(
                left,
                tutorial.card.top + 80.0,
                right,
                tutorial.card.top + 116.0,
            ),
            &b.text_secondary,
        );
        let tile_w = ((right - left - 24.0) / 3.0).max(60.0);
        let tile_top = tutorial.card.top + 124.0;
        // The simulated before/after states never borrow the real folder listing.
        let (labels, marks, highlighted) =
            i18n::history_practice_tiles(self.lang, state.result_step);
        for (index, label) in labels.iter().enumerate() {
            let x = left + index as f32 * (tile_w + 12.0);
            let rect = RectF::new(x, tile_top, x + tile_w, tile_top + 68.0);
            let active = highlighted[index];
            fill_rr(
                ctx,
                rect,
                Radii::SM,
                if active {
                    &b.surface_selected
                } else {
                    &b.surface_input
                },
            );
            stroke_rr(
                ctx,
                rect,
                Radii::SM,
                if active {
                    &b.accent_primary
                } else {
                    &b.border_subtle
                },
                1.0,
            );
            let mark = marks[index];
            self.draw_text(
                ctx,
                mark,
                &self.fmt_ui_title,
                RectF::new(
                    rect.left + 8.0,
                    rect.top + 4.0,
                    rect.right - 8.0,
                    rect.top + 34.0,
                ),
                if active {
                    &b.accent_primary
                } else {
                    &b.text_muted
                },
            );
            self.draw_text(
                ctx,
                label,
                &self.fmt_ui_sm,
                RectF::new(
                    rect.left + 6.0,
                    rect.top + 38.0,
                    rect.right - 4.0,
                    rect.bottom - 2.0,
                ),
                &b.text_secondary,
            );
        }
        let instruction = if state.completed {
            i18n::history_tutorial_result(self.lang, 4)
        } else {
            i18n::history_tutorial_instruction(self.lang, state.step)
        };
        self.draw_text(
            ctx,
            instruction,
            &self.fmt_wrap_sm,
            RectF::new(
                left,
                tutorial.card.top + 208.0,
                right,
                tutorial.card.top + 262.0,
            ),
            &b.text_primary,
        );
        if let Some(step) = state.result_step {
            let result = i18n::history_tutorial_result(self.lang, step);
            fill_rr(
                ctx,
                RectF::new(
                    left,
                    tutorial.card.top + 270.0,
                    right,
                    tutorial.card.top + 316.0,
                ),
                Radii::SM,
                &b.accent_subtle,
            );
            self.draw_text(
                ctx,
                result,
                &self.fmt_wrap_sm,
                RectF::new(
                    left + 10.0,
                    tutorial.card.top + 276.0,
                    right - 10.0,
                    tutorial.card.top + 312.0,
                ),
                &b.status_success,
            );
        }
        self.draw_history_button(
            ctx,
            b,
            tutorial.exit_btn,
            i18n::history_tutorial_exit(self.lang),
            false,
            hover == Some(HitTarget::HistoryTutorialExit),
            true,
        );
        self.draw_history_button(
            ctx,
            b,
            tutorial.back_btn,
            i18n::history_tutorial_back(self.lang),
            false,
            hover == Some(HitTarget::HistoryTutorialBack),
            state.result_step.is_some() || state.completed,
        );
        self.draw_history_button(
            ctx,
            b,
            tutorial.reset_btn,
            i18n::history_tutorial_reset(self.lang),
            false,
            hover == Some(HitTarget::HistoryTutorialReset),
            true,
        );
        let completed = state.completed;
        self.draw_history_button(
            ctx,
            b,
            tutorial.primary_btn,
            i18n::history_tutorial_primary(self.lang, state.step, completed),
            true,
            hover
                == Some(if completed {
                    HitTarget::HistoryTutorialReset
                } else {
                    HitTarget::HistoryTutorialAdvance
                }),
            true,
        );
    }

    fn draw_history_timeline(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        timeline: &HistoryTimelineLayout,
        ui: &HistoryUiState,
        hover: Option<HitTarget>,
    ) {
        fill_rr(ctx, timeline.panel, Radii::MD, &b.surface_input);
        stroke_rr(ctx, timeline.panel, Radii::MD, &b.border_subtle, 1.0);
        let branch_name = ui
            .current_branch()
            .map(|branch| crate::history_layout::branch_display_name(self.lang, branch, None))
            .unwrap_or_else(|| i18n::history_main_plan(self.lang).to_owned());
        let chain_len = ui.active_chain_chronological().len();
        self.draw_text(
            ctx,
            &i18n::history_plan_header(self.lang, &branch_name, chain_len),
            &self.fmt_ui_bold,
            timeline.header,
            &b.text_primary,
        );

        let line_x = timeline.panel.left + 34.0;
        draw_vline(
            ctx,
            line_x,
            timeline.viewport.top + 6.0,
            timeline.viewport.bottom - 4.0,
            &b.border_strong,
        );
        if timeline.rows.is_empty() {
            self.draw_text(
                ctx,
                i18n::history_preview_loading(self.lang),
                &self.fmt_ui_sm,
                RectF::new(
                    timeline.viewport.left + 52.0,
                    timeline.viewport.top + 20.0,
                    timeline.viewport.right - 12.0,
                    timeline.viewport.top + 48.0,
                ),
                &b.text_muted,
            );
        }
        for (id, rect) in &timeline.rows {
            let Some(note) = ui.note(*id) else { continue };
            let selected = ui.selected_note == Some(*id);
            let is_hover = hover == Some(HitTarget::HistoryNote { snapshot_id: *id });
            let card = RectF::new(
                rect.left + 48.0,
                rect.top + 2.0,
                rect.right,
                rect.bottom - 2.0,
            );
            if selected {
                fill_rr(ctx, card, Radii::SM, &b.surface_selected);
                stroke_rr(ctx, card, Radii::SM, &b.accent_primary, 1.0);
            } else {
                fill_rr(ctx, card, Radii::SM, &b.surface_canvas);
                stroke_rr(
                    ctx,
                    card,
                    Radii::SM,
                    if is_hover {
                        &b.border_strong
                    } else {
                        &b.border_subtle
                    },
                    1.0,
                );
            }

            let cx = rect.left + 24.0;
            let cy = (card.top + card.bottom) * 0.5;
            let color = self.history_branch_brush(b, self.history_note_branch_index(ui, *id));
            fill_circle(ctx, cx, cy, 9.5, &b.surface_input);
            if note.is_manual_point() {
                stroke_circle(ctx, cx, cy, 9.0, &b.status_warning, 1.6);
                icons::draw_star(
                    ctx,
                    RectF::new(cx - 7.0, cy - 7.0, cx + 7.0, cy + 7.0),
                    &b.status_warning,
                    true,
                );
            } else {
                stroke_circle(
                    ctx,
                    cx,
                    cy,
                    if note.is_current { 9.0 } else { 8.0 },
                    if selected || note.is_current {
                        &b.accent_primary
                    } else {
                        color
                    },
                    if note.is_current { 2.2 } else { 1.5 },
                );
                fill_circle(
                    ctx,
                    cx,
                    cy,
                    if note.is_current { 4.4 } else { 3.2 },
                    if note.is_current {
                        &b.accent_primary
                    } else {
                        color
                    },
                );
            }

            let time_rect = RectF::new(
                card.left + 12.0,
                card.top + 5.0,
                card.right - 82.0,
                card.top + 21.0,
            );
            self.draw_text(
                ctx,
                &note.time_label,
                &self.fmt_ui_sm,
                time_rect,
                &b.text_muted,
            );
            let badge = i18n::history_note_badge(self.lang, note.kind);
            if !badge.is_empty() {
                let badge_color = if note.is_manual_point() {
                    &b.status_warning
                } else {
                    &b.text_muted
                };
                self.draw_text(
                    ctx,
                    badge,
                    &self.fmt_ui_sm,
                    RectF::new(
                        card.left + 92.0,
                        card.top + 5.0,
                        card.right - 80.0,
                        card.top + 21.0,
                    ),
                    badge_color,
                );
            }
            if note.is_current {
                let pill = RectF::new(
                    card.right - 76.0,
                    card.top + 7.0,
                    card.right - 8.0,
                    card.top + 24.0,
                );
                fill_rr(ctx, pill, Radii::PILL, &b.accent_subtle);
                self.draw_text(
                    ctx,
                    i18n::history_current_badge(self.lang),
                    &self.fmt_ui_sm,
                    pill,
                    &b.accent_primary,
                );
            }
            self.draw_text(
                ctx,
                &clip_cols(&note.title, 48),
                &self.fmt_ui_bold,
                RectF::new(
                    card.left + 12.0,
                    card.top + 20.0,
                    card.right - 10.0,
                    card.top + 43.0,
                ),
                &b.text_primary,
            );
            self.draw_text(
                ctx,
                &clip_cols(&note.subtitle, 52),
                &self.fmt_ui_sm,
                RectF::new(
                    card.left + 12.0,
                    card.top + 42.0,
                    card.right - 10.0,
                    card.bottom - 2.0,
                ),
                &b.text_secondary,
            );
        }
        self.draw_history_preview(ctx, b, &timeline.preview, ui, hover);
    }

    fn draw_history_graph(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        graph: &HistoryGraphLayout,
        ui: &HistoryUiState,
        hover: Option<HitTarget>,
    ) {
        fill_rr(ctx, graph.panel, Radii::MD, &b.surface_input);
        stroke_rr(ctx, graph.panel, Radii::MD, &b.border_subtle, 1.0);
        self.draw_text(
            ctx,
            i18n::history_graph_header(self.lang),
            &self.fmt_ui_bold,
            graph.header,
            &b.text_primary,
        );
        if let Some(overview) = &ui.overview {
            for legend in &graph.legend {
                let Some(branch) = overview
                    .branches
                    .iter()
                    .find(|branch| branch.id == legend.branch_id)
                else {
                    continue;
                };
                let is_current = overview.current_branch == branch.id;
                if is_current {
                    fill_rr(ctx, legend.rect, Radii::PILL, &b.accent_subtle);
                } else {
                    fill_rr(ctx, legend.rect, Radii::PILL, &b.surface_canvas);
                }
                let idx = crate::history_layout::branch_color_index(overview, branch.id);
                let color = self.history_branch_brush(b, idx);
                fill_circle(
                    ctx,
                    legend.rect.left + 13.0,
                    (legend.rect.top + legend.rect.bottom) * 0.5,
                    4.0,
                    color,
                );
                let name = crate::history_layout::branch_display_name(self.lang, branch, None);
                self.draw_text(
                    ctx,
                    &clip_cols(&name, 16),
                    &self.fmt_ui_sm,
                    RectF::new(
                        legend.rect.left + 23.0,
                        legend.rect.top,
                        legend.rect.right - 6.0,
                        legend.rect.bottom,
                    ),
                    if is_current {
                        &b.accent_primary
                    } else {
                        &b.text_secondary
                    },
                );
            }
        }
        for (control, rect) in &graph.controls {
            let (label, target, primary) = match control {
                crate::history_layout::HistoryGraphControl::ZoomOut => {
                    ("−", HitTarget::HistoryGraphZoomOut, false)
                }
                crate::history_layout::HistoryGraphControl::ZoomIn => {
                    ("+", HitTarget::HistoryGraphZoomIn, false)
                }
                crate::history_layout::HistoryGraphControl::Fit => (
                    i18n::history_graph_fit(self.lang),
                    HitTarget::HistoryGraphFit,
                    false,
                ),
                crate::history_layout::HistoryGraphControl::Fold => (
                    i18n::history_graph_fold(self.lang, ui.graph_folded),
                    HitTarget::HistoryGraphFold,
                    false,
                ),
                crate::history_layout::HistoryGraphControl::Locate => (
                    i18n::history_graph_locate(self.lang),
                    HitTarget::HistoryGraphLocateCurrent,
                    true,
                ),
            };
            self.draw_history_button(
                ctx,
                b,
                *rect,
                label,
                primary,
                hover == Some(target),
                ui.busy.is_none(),
            );
        }
        // SAFETY: Called during an active Direct2D draw frame; the matching pop is below and
        // every node/edge draw in between is straight-line code with no early return.
        unsafe {
            ctx.PushAxisAlignedClip(&to_d2d_rect(graph.viewport), D2D1_ANTIALIAS_MODE_ALIASED)
        };
        let mut visible: std::collections::HashMap<u64, RectF> = std::collections::HashMap::new();
        for (id, rect) in &graph.nodes {
            visible.insert(*id, *rect);
        }
        for (parent, child) in &graph.edges {
            if let (Some(parent_rect), Some(child_rect)) = (visible.get(parent), visible.get(child))
            {
                let color =
                    self.history_branch_brush(b, self.history_note_branch_index(ui, *child));
                let p0 = (
                    parent_rect.right,
                    (parent_rect.top + parent_rect.bottom) * 0.5,
                );
                let p1 = (child_rect.left, (child_rect.top + child_rect.bottom) * 0.5);
                draw_curve(ctx, p0, p1, color, 1.7);
            }
        }
        for (id, rect) in &graph.nodes {
            let Some(note) = ui.note(*id) else { continue };
            let selected = ui.selected_note == Some(*id);
            let is_hover = hover == Some(HitTarget::HistoryNote { snapshot_id: *id });
            let color = self.history_branch_brush(b, self.history_note_branch_index(ui, *id));
            fill_rr(
                ctx,
                *rect,
                Radii::MD,
                if selected {
                    &b.surface_selected
                } else {
                    &b.surface_canvas
                },
            );
            stroke_rr(
                ctx,
                *rect,
                Radii::MD,
                if selected {
                    &b.accent_primary
                } else if is_hover {
                    &b.border_strong
                } else {
                    color
                },
                if selected { 1.6 } else { 1.1 },
            );
            let bar = RectF::new(
                rect.left + 2.0,
                rect.top + 9.0,
                rect.left + 5.0,
                rect.bottom - 9.0,
            );
            fill_rr(ctx, bar, Radii::PILL, color);
            let time_text = if selected && !note.is_current {
                format!(
                    "{} · {}",
                    i18n::history_previewing_label(self.lang),
                    note.time_label
                )
            } else {
                note.time_label.clone()
            };
            let time_cols = (((rect.width() - 34.0) / 7.2).floor() as usize).clamp(8, 30);
            self.draw_text(
                ctx,
                &clip_cols(&time_text, time_cols),
                &self.fmt_ui_sm,
                RectF::new(
                    rect.left + 11.0,
                    rect.top + 4.0,
                    rect.right - 20.0,
                    rect.top + 20.0,
                ),
                &b.text_muted,
            );
            if note.is_current {
                fill_circle(
                    ctx,
                    rect.right - 12.0,
                    rect.top + 13.0,
                    3.4,
                    &b.accent_primary,
                );
            } else if note.is_manual_point() {
                icons::draw_star(
                    ctx,
                    RectF::new(
                        rect.right - 20.0,
                        rect.top + 4.0,
                        rect.right - 6.0,
                        rect.top + 18.0,
                    ),
                    &b.status_warning,
                    true,
                );
            }
            let title_cols = (((rect.width() - 22.0) / 7.2).floor() as usize).max(6);
            self.draw_text(
                ctx,
                &clip_cols(&note.title, title_cols),
                &self.fmt_ui_bold,
                RectF::new(
                    rect.left + 11.0,
                    rect.top + 18.0,
                    rect.right - 6.0,
                    rect.bottom - 3.0,
                ),
                &b.text_primary,
            );
        }
        // SAFETY: Pairs with `PushAxisAlignedClip` above; all nodes/edges are now drawn.
        unsafe { ctx.PopAxisAlignedClip() };
        self.draw_history_preview(ctx, b, &graph.preview, ui, hover);
    }

    fn draw_history_preview(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        preview: &HistoryPreviewLayout,
        ui: &HistoryUiState,
        hover: Option<HitTarget>,
    ) {
        fill_rr(ctx, preview.panel, Radii::MD, &b.surface_input);
        stroke_rr(ctx, preview.panel, Radii::MD, &b.border_subtle, 1.0);
        let Some(note) = ui.selected() else {
            self.draw_text(
                ctx,
                i18n::history_preview_loading(self.lang),
                &self.fmt_ui_sm,
                RectF::new(
                    preview.panel.left + 16.0,
                    preview.panel.top + 16.0,
                    preview.panel.right - 16.0,
                    preview.panel.top + 40.0,
                ),
                &b.text_muted,
            );
            return;
        };
        self.draw_text(
            ctx,
            &note.title,
            &self.fmt_ui_lg,
            preview.title_rect,
            &b.text_primary,
        );
        let badge = i18n::history_note_badge(self.lang, note.kind);
        let meta = if note.is_current && badge.is_empty() {
            format!(
                "{}  ·  {}",
                note.time_label,
                i18n::history_preview_footer(self.lang)
            )
        } else if note.is_current {
            format!(
                "{}  ·  {}",
                note.time_label,
                i18n::history_current_badge(self.lang)
            )
        } else if badge.is_empty() {
            format!(
                "{}  ·  {}  ·  {}",
                i18n::history_previewing_label(self.lang),
                note.time_label,
                i18n::history_preview_footer(self.lang)
            )
        } else {
            format!(
                "{}  ·  {}  ·  {}",
                i18n::history_previewing_label(self.lang),
                note.time_label,
                badge
            )
        };
        self.draw_text_tnum(
            ctx,
            &clip_cols(&meta, 50),
            &self.fmt_tnum_left,
            preview.meta_rect,
            if note.is_manual_point() {
                &b.status_warning
            } else {
                &b.text_secondary
            },
        );

        let actions_enabled = ui.busy.is_none();
        if let Some(rect) = preview.return_now_btn {
            self.draw_history_button(
                ctx,
                b,
                rect,
                i18n::history_return_now_button(self.lang),
                false,
                hover == Some(HitTarget::HistoryReturnNow),
                actions_enabled,
            );
        }
        self.draw_history_button(
            ctx,
            b,
            preview.compare_btn,
            i18n::history_compare_button(self.lang),
            false,
            hover == Some(HitTarget::HistoryCompareWithCurrent),
            actions_enabled,
        );
        if let Some((target, rect)) = preview.undo_btn {
            self.draw_history_button(
                ctx,
                b,
                rect,
                i18n::history_undo_restore_button(self.lang),
                false,
                hover == Some(HitTarget::HistoryUndo { target }),
                actions_enabled,
            );
        }
        if let Some((other, rect)) = preview.merge_btn {
            self.draw_history_button(
                ctx,
                b,
                rect,
                i18n::history_merge_button(self.lang),
                false,
                hover == Some(HitTarget::HistoryMerge { other }),
                actions_enabled,
            );
        }
        if let Some((snapshot_id, pinned, rect)) = preview.pin_btn {
            self.draw_history_button(
                ctx,
                b,
                rect,
                i18n::history_pin_button(self.lang, pinned),
                false,
                hover == Some(HitTarget::HistoryTogglePin { snapshot_id }),
                actions_enabled,
            );
        }
        if let Some((target, rect)) = preview.restore_btn {
            self.draw_history_button(
                ctx,
                b,
                rect,
                i18n::history_restore_button(self.lang),
                true,
                hover == Some(HitTarget::HistoryRestore { target }),
                actions_enabled,
            );
        } else if note.is_current {
            let pill = RectF::new(
                (preview.panel.right - 112.0).max(preview.panel.left + 16.0),
                preview.panel.top + 66.0,
                preview.panel.right - 16.0,
                preview.panel.top + 94.0,
            );
            fill_rr(ctx, pill, Radii::PILL, &b.accent_subtle);
            self.draw_text(
                ctx,
                i18n::history_at_current(self.lang),
                &self.fmt_ui_bold,
                pill,
                &b.accent_primary,
            );
        }

        if !ui.preview_folder.is_empty() {
            let hovered = hover == Some(HitTarget::HistoryPreviewParent);
            if hovered {
                fill_rr(ctx, preview.up_btn, Radii::SM, &b.surface_hover);
            }
            icons::draw_arrow_up(ctx, preview.up_btn, &b.text_secondary);
        }
        let crumb_left = if ui.preview_folder.is_empty() {
            preview.crumbs_rect.left
        } else {
            preview.up_btn.right + 8.0
        };
        self.draw_text(
            ctx,
            &clip_cols(
                &i18n::history_root_crumbs(self.lang, &ui.preview_folder),
                58,
            ),
            &self.fmt_ui_bold,
            RectF::new(
                crumb_left,
                preview.crumbs_rect.top,
                preview.crumbs_rect.right,
                preview.crumbs_rect.bottom,
            ),
            &b.accent_primary,
        );

        let (name_h, date_h, size_h) = i18n::history_preview_table(self.lang);
        self.draw_text(
            ctx,
            name_h,
            &self.fmt_ui_sm,
            RectF::new(
                preview.viewport.left + 8.0,
                preview.table_header.top,
                preview.name_right,
                preview.table_header.bottom,
            ),
            &b.text_muted,
        );
        if preview.date_left < preview.size_left - 8.0 {
            self.draw_text(
                ctx,
                date_h,
                &self.fmt_ui_sm,
                RectF::new(
                    preview.date_left,
                    preview.table_header.top,
                    preview.size_left - 4.0,
                    preview.table_header.bottom,
                ),
                &b.text_muted,
            );
        }
        self.draw_text(
            ctx,
            size_h,
            &self.fmt_ui_sm,
            RectF::new(
                preview.size_left,
                preview.table_header.top,
                preview.viewport.right - 6.0,
                preview.table_header.bottom,
            ),
            &b.text_muted,
        );
        draw_hline(
            ctx,
            preview.viewport.left,
            preview.viewport.right,
            preview.table_header.bottom,
            &b.border_subtle,
        );

        if ui.preview_loading {
            self.draw_text(
                ctx,
                i18n::history_preview_loading(self.lang),
                &self.fmt_ui_sm,
                RectF::new(
                    preview.viewport.left + 10.0,
                    preview.viewport.top + 16.0,
                    preview.viewport.right - 10.0,
                    preview.viewport.top + 42.0,
                ),
                &b.text_secondary,
            );
        } else if let Some(error) = &ui.preview_error {
            self.draw_text(
                ctx,
                &clip_cols(error, 64),
                &self.fmt_ui_sm,
                RectF::new(
                    preview.viewport.left + 10.0,
                    preview.viewport.top + 16.0,
                    preview.viewport.right - 10.0,
                    preview.viewport.top + 42.0,
                ),
                &b.status_danger,
            );
        } else if ui.preview_rows.is_empty() {
            self.draw_text(
                ctx,
                i18n::history_preview_empty(self.lang),
                &self.fmt_ui_sm,
                RectF::new(
                    preview.viewport.left + 10.0,
                    preview.viewport.top + 20.0,
                    preview.viewport.right - 10.0,
                    preview.viewport.top + 48.0,
                ),
                &b.text_muted,
            );
        }

        for (index, row_rect) in &preview.rows {
            let Some(row) = ui.preview_rows.get(*index) else {
                continue;
            };
            if hover == Some(HitTarget::HistoryPreviewRow { index: *index }) {
                fill_rr(ctx, *row_rect, Radii::XS, &b.surface_hover);
            }
            let icon_rect = RectF::new(
                row_rect.left + 10.0,
                row_rect.top + 6.0,
                row_rect.left + 30.0,
                row_rect.bottom - 6.0,
            );
            let ext = row.name.rsplit_once('.').map_or("", |(_, ext)| ext);
            icons::draw_file_icon(
                ctx,
                icon_rect,
                if row.is_dir {
                    core_model::EntryKind::Directory
                } else {
                    core_model::EntryKind::File
                },
                ext,
                icons::FileIconBrushes {
                    folder_fill: &b.icon_folder_fill,
                    folder_stroke: &b.icon_folder_stroke,
                    accent: file_accent_brush(b, ext),
                    muted: &b.text_muted,
                },
            );
            let name_cols =
                (((preview.name_right - (row_rect.left + 38.0)) / 7.0).floor() as usize).max(6);
            self.draw_text(
                ctx,
                &clip_cols(&row.name, name_cols),
                &self.fmt_ui,
                RectF::new(
                    row_rect.left + 38.0,
                    row_rect.top,
                    preview.name_right,
                    row_rect.bottom,
                ),
                &b.text_primary,
            );
            if preview.date_left < preview.size_left - 8.0 {
                let stamp = format_unix_ns(row.modified_ms.saturating_mul(1_000_000));
                self.draw_text_tnum(
                    ctx,
                    &stamp,
                    &self.fmt_tnum_right,
                    RectF::new(
                        preview.date_left,
                        row_rect.top,
                        preview.size_left - 4.0,
                        row_rect.bottom,
                    ),
                    &b.text_secondary,
                );
            }
            let size_text = if row.is_dir {
                "—".to_owned()
            } else {
                format_size(row.size)
            };
            self.draw_text_tnum(
                ctx,
                &size_text,
                &self.fmt_tnum_right,
                RectF::new(
                    preview.size_left,
                    row_rect.top,
                    preview.viewport.right - 6.0,
                    row_rect.bottom,
                ),
                &b.text_secondary,
            );
        }

        self.draw_text_tnum(
            ctx,
            &i18n::history_preview_counts(
                self.lang,
                ui.preview_total_files,
                &format_size(ui.preview_total_bytes),
            ),
            &self.fmt_tnum_left,
            preview.footer,
            &b.text_secondary,
        );
        self.draw_text(
            ctx,
            i18n::history_preview_footer(self.lang),
            &self.fmt_ui_sm,
            RectF::new(
                preview.footer.left + preview.footer.width() * 0.5,
                preview.footer.top,
                preview.footer.right,
                preview.footer.bottom,
            ),
            &b.text_muted,
        );
    }

    // Picker primitive: the two arrow hit rectangles are passed separately to keep the shared
    // layout as the single source of truth for painting and hit-testing.
    #[allow(clippy::too_many_arguments)]
    fn draw_compare_picker(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        ui: &HistoryUiState,
        side: HistoryCompareSide,
        card: RectF,
        prev: RectF,
        next: RectF,
        hover: Option<HitTarget>,
    ) {
        fill_rr(ctx, card, Radii::SM, &b.surface_canvas);
        stroke_rr(ctx, card, Radii::SM, &b.border_subtle, 1.0);
        let prev_hover = hover == Some(HitTarget::HistoryCompareStep { side, delta: -1 });
        let next_hover = hover == Some(HitTarget::HistoryCompareStep { side, delta: 1 });
        if prev_hover {
            fill_rr(ctx, prev, Radii::XS, &b.surface_hover);
        }
        if next_hover {
            fill_rr(ctx, next, Radii::XS, &b.surface_hover);
        }
        icons::draw_arrow_left(ctx, prev, &b.text_secondary);
        icons::draw_arrow_right(ctx, next, &b.text_secondary);
        let label = match side {
            HistoryCompareSide::From => i18n::history_compare_older(self.lang),
            HistoryCompareSide::To => i18n::history_compare_newer(self.lang),
        };
        let (time, title) = ui
            .compare_label(side)
            .map(|note| (note.time_label.as_str(), note.title.as_str()))
            .unwrap_or(("", "—"));
        let inner = RectF::new(
            prev.right + 6.0,
            card.top + 2.0,
            next.left - 6.0,
            card.bottom - 2.0,
        );
        self.draw_text_tnum(
            ctx,
            &format!("{}  ·  {}", label, time),
            &self.fmt_tnum_left,
            RectF::new(inner.left, inner.top, inner.right, inner.top + 17.0),
            &b.text_muted,
        );
        self.draw_text(
            ctx,
            &clip_cols(title, 30),
            &self.fmt_ui_bold,
            RectF::new(inner.left, inner.top + 15.0, inner.right, inner.bottom),
            &b.text_primary,
        );
    }

    fn draw_history_compare(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        compare: &HistoryCompareLayout,
        ui: &HistoryUiState,
        hover: Option<HitTarget>,
    ) {
        fill_rr(ctx, compare.panel, Radii::MD, &b.surface_input);
        stroke_rr(ctx, compare.panel, Radii::MD, &b.border_subtle, 1.0);
        self.draw_compare_picker(
            ctx,
            b,
            ui,
            HistoryCompareSide::From,
            compare.from_card,
            compare.from_prev,
            compare.from_next,
            hover,
        );
        self.draw_compare_picker(
            ctx,
            b,
            ui,
            HistoryCompareSide::To,
            compare.to_card,
            compare.to_prev,
            compare.to_next,
            hover,
        );
        let swap_hover = hover == Some(HitTarget::HistoryCompareSwap);
        fill_rr(
            ctx,
            compare.swap_btn,
            Radii::SM,
            if swap_hover {
                &b.surface_hover
            } else {
                &b.surface_canvas
            },
        );
        stroke_rr(ctx, compare.swap_btn, Radii::SM, &b.border_subtle, 1.0);
        self.draw_text(
            ctx,
            "⇄",
            &self.fmt_ui_lg,
            compare.swap_btn,
            &b.text_secondary,
        );
        if compare.summary_rect.width() > 90.0 {
            let summary = i18n::history_compare_counts(self.lang, &ui.compare_counts);
            if !summary.is_empty() {
                self.draw_text_tnum(
                    ctx,
                    &clip_cols(&summary, 52),
                    &self.fmt_tnum_left,
                    RectF::new(
                        compare.summary_rect.left,
                        compare.summary_rect.top + 8.0,
                        compare.summary_rect.right,
                        compare.summary_rect.bottom - 8.0,
                    ),
                    &b.text_secondary,
                );
            }
        }

        fill_rr(ctx, compare.table_header, Radii::XS, &b.surface_canvas);
        let (left_h, right_h) = i18n::history_compare_table(self.lang);
        self.draw_text(
            ctx,
            left_h,
            &self.fmt_ui_sm,
            RectF::new(
                compare.left_x,
                compare.table_header.top,
                compare.mid_x - 8.0,
                compare.table_header.bottom,
            ),
            &b.text_muted,
        );
        self.draw_text(
            ctx,
            right_h,
            &self.fmt_ui_sm,
            RectF::new(
                compare.right_x,
                compare.table_header.top,
                compare.right_end,
                compare.table_header.bottom,
            ),
            &b.text_muted,
        );

        if ui.compare_loading {
            self.draw_text(
                ctx,
                i18n::history_compare_loading(self.lang),
                &self.fmt_ui_sm,
                RectF::new(
                    compare.viewport.left + 24.0,
                    compare.viewport.top + 30.0,
                    compare.viewport.right - 24.0,
                    compare.viewport.top + 58.0,
                ),
                &b.text_secondary,
            );
        } else if let Some(error) = &ui.compare_error {
            self.draw_text(
                ctx,
                &clip_cols(error, 90),
                &self.fmt_ui_sm,
                RectF::new(
                    compare.viewport.left + 24.0,
                    compare.viewport.top + 30.0,
                    compare.viewport.right - 24.0,
                    compare.viewport.top + 58.0,
                ),
                &b.status_danger,
            );
        } else if ui.compare_rows.is_empty() {
            self.draw_text(
                ctx,
                i18n::history_compare_empty(self.lang),
                &self.fmt_ui_sm,
                RectF::new(
                    compare.viewport.left + 24.0,
                    compare.viewport.top + 30.0,
                    compare.viewport.right - 24.0,
                    compare.viewport.top + 58.0,
                ),
                &b.text_muted,
            );
        }

        for (index, row_rect) in &compare.rows {
            let Some(row) = ui.compare_rows.get(*index) else {
                continue;
            };
            let kind = row.kind.unwrap_or(HistoryDiffKind::Modified);
            let color = diff_brush(b, kind);
            let badge_rect = RectF::new(
                row_rect.left + 8.0,
                row_rect.top + 5.0,
                row_rect.left + 26.0,
                row_rect.bottom - 5.0,
            );
            fill_rr(ctx, badge_rect, Radii::XS, &b.surface_canvas);
            self.draw_text(
                ctx,
                i18n::history_diff_letter(self.lang, kind),
                &self.fmt_ui_center,
                badge_rect,
                color,
            );
            let left_path_rect = RectF::new(
                compare.left_x,
                row_rect.top,
                compare.mid_x - 82.0,
                row_rect.bottom,
            );
            let left_size_rect = RectF::new(
                compare.mid_x - 80.0,
                row_rect.top,
                compare.mid_x - 4.0,
                row_rect.bottom,
            );
            let right_path_rect = RectF::new(
                compare.right_x,
                row_rect.top,
                compare.right_end - 74.0,
                row_rect.bottom,
            );
            let right_size_rect = RectF::new(
                compare.right_end - 72.0,
                row_rect.top,
                compare.right_end,
                row_rect.bottom,
            );
            let left_cols =
                (((left_path_rect.right - left_path_rect.left) / 7.0).floor() as usize).max(6);
            let right_cols =
                (((right_path_rect.right - right_path_rect.left) / 7.0).floor() as usize).max(6);
            if kind != HistoryDiffKind::Added {
                let path = row.from_path.as_deref().unwrap_or(&row.path);
                self.draw_text(
                    ctx,
                    &clip_cols(path, left_cols),
                    &self.fmt_ui,
                    left_path_rect,
                    if kind == HistoryDiffKind::Removed {
                        &b.text_primary
                    } else {
                        &b.text_secondary
                    },
                );
                if !row.is_dir {
                    if let Some(size) = row.size_before {
                        self.draw_text_tnum(
                            ctx,
                            &format_size(size),
                            &self.fmt_tnum_right,
                            left_size_rect,
                            &b.text_muted,
                        );
                    }
                }
            }
            if kind != HistoryDiffKind::Removed {
                self.draw_text(
                    ctx,
                    &clip_cols(&row.path, right_cols),
                    &self.fmt_ui,
                    right_path_rect,
                    &b.text_primary,
                );
                if !row.is_dir {
                    if let Some(size) = row.size_after {
                        self.draw_text_tnum(
                            ctx,
                            &format_size(size),
                            &self.fmt_tnum_right,
                            right_size_rect,
                            &b.text_secondary,
                        );
                    }
                }
            }
            let arrow = RectF::new(
                compare.mid_x,
                row_rect.top + 6.0,
                compare.mid_x + 26.0,
                row_rect.bottom - 6.0,
            );
            icons::draw_arrow_right(ctx, arrow, color);
            draw_hline(
                ctx,
                row_rect.left + 8.0,
                row_rect.right - 8.0,
                row_rect.bottom,
                &b.border_subtle,
            );
        }
        self.draw_text(
            ctx,
            i18n::history_compare_hint(self.lang),
            &self.fmt_ui_sm,
            RectF::new(
                compare.footer.left,
                compare.footer.top,
                compare.footer.left + compare.footer.width() * 0.72,
                compare.footer.bottom,
            ),
            &b.text_muted,
        );
    }

    fn draw_history_dialog(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        sheet: &HistorySheetLayout,
        dialog: &HistoryDialogLayout,
        ui: &HistoryUiState,
        hover: Option<HitTarget>,
    ) {
        fill_rr(ctx, sheet.bounds, Radii::MD, &b.shadow_overlay);
        let shadow = RectF::new(
            dialog.card.left + 4.0,
            dialog.card.top + 8.0,
            dialog.card.right + 4.0,
            dialog.card.bottom + 10.0,
        );
        fill_rr(ctx, shadow, Radii::MD, &b.shadow_overlay);
        fill_rr(ctx, dialog.card, Radii::MD, &b.surface_elevated);
        stroke_rr(ctx, dialog.card, Radii::MD, &b.border_strong, 1.0);

        match dialog.kind {
            HistoryDialogKind::Waiting => {
                self.draw_text(
                    ctx,
                    i18n::history_dialog_checking(self.lang),
                    &self.fmt_ui_title,
                    dialog.title_rect,
                    &b.text_primary,
                );
                self.draw_text(
                    ctx,
                    i18n::history_dialog_checking_hint(self.lang),
                    &self.fmt_wrap_sm,
                    RectF::new(
                        dialog.subtitle_rect.left,
                        dialog.subtitle_rect.top + 6.0,
                        dialog.subtitle_rect.right,
                        dialog.summary_rect.bottom,
                    ),
                    &b.text_secondary,
                );
                self.draw_history_button(
                    ctx,
                    b,
                    dialog.cancel_btn,
                    i18n::history_dialog_stop_waiting(self.lang),
                    false,
                    hover == Some(HitTarget::HistoryCancelDialog),
                    true,
                );
            }
            HistoryDialogKind::Restore => {
                let Some(plan) = &ui.restore_plan else { return };
                let undo = plan.is_undo_of_restore();
                let noop = plan.is_noop();
                let selected = !plan.selected_paths.is_empty();
                let (title, subtitle) = if noop {
                    (
                        i18n::history_restore_noop_title(self.lang).to_owned(),
                        format!("{}  ·  {}", plan.target_title, plan.target_time),
                    )
                } else if selected {
                    (
                        i18n::history_restore_selected_title(self.lang).to_owned(),
                        i18n::history_restore_selected_subtitle(
                            self.lang,
                            &plan.selected_paths,
                            &plan.target_time,
                        ),
                    )
                } else if undo {
                    (
                        i18n::history_restore_undo_title(self.lang).to_owned(),
                        i18n::history_restore_dialog_target(
                            self.lang,
                            &plan.target_title,
                            &plan.target_time,
                        ),
                    )
                } else {
                    (
                        i18n::history_restore_dialog_title(self.lang).to_owned(),
                        i18n::history_restore_dialog_target(
                            self.lang,
                            &plan.target_title,
                            &plan.target_time,
                        ),
                    )
                };
                self.draw_text(
                    ctx,
                    &title,
                    &self.fmt_ui_title,
                    dialog.title_rect,
                    &b.text_primary,
                );
                if noop {
                    self.draw_text(
                        ctx,
                        &subtitle,
                        &self.fmt_ui_bold,
                        dialog.subtitle_rect,
                        &b.text_secondary,
                    );
                    self.draw_text(
                        ctx,
                        i18n::history_restore_noop_hint(self.lang),
                        &self.fmt_wrap_sm,
                        RectF::new(
                            dialog.summary_rect.left,
                            dialog.summary_rect.top,
                            dialog.summary_rect.right,
                            dialog.summary_rect.bottom + 20.0,
                        ),
                        &b.text_secondary,
                    );
                    self.draw_history_button(
                        ctx,
                        b,
                        dialog.cancel_btn,
                        i18n::history_dialog_understood(self.lang),
                        true,
                        hover == Some(HitTarget::HistoryCancelDialog),
                        true,
                    );
                    return;
                }
                self.draw_text(
                    ctx,
                    &clip_cols(&subtitle, 68),
                    &self.fmt_ui_bold,
                    dialog.subtitle_rect,
                    &b.text_secondary,
                );
                let counts_line = format!(
                    "{}  {}",
                    i18n::history_restore_impact(self.lang),
                    i18n::history_change_summary(self.lang, &plan.counts, true)
                );
                self.draw_text(
                    ctx,
                    &clip_cols(&counts_line, 68),
                    &self.fmt_ui_bold,
                    RectF::new(
                        dialog.summary_rect.left,
                        dialog.summary_rect.top,
                        dialog.summary_rect.right,
                        dialog.summary_rect.top + 18.0,
                    ),
                    &b.text_primary,
                );
                let safety = i18n::history_restore_safety_short(self.lang);
                let space_text = match plan.available_bytes {
                    Some(available) => match self.lang {
                        crate::i18n::UiLang::Zh => format!(
                            "空间：可用 {}，需要 {}",
                            format_size(available),
                            format_size(plan.required_bytes)
                        ),
                        crate::i18n::UiLang::En => format!(
                            "Space: {} available, {} required",
                            format_size(available),
                            format_size(plan.required_bytes)
                        ),
                    },
                    None => match self.lang {
                        crate::i18n::UiLang::Zh => "空间：可用空间未知，只能另存".to_owned(),
                        crate::i18n::UiLang::En => {
                            "Space: free space unknown; save as only".to_owned()
                        }
                    },
                };
                let backup_text = match self.lang {
                    crate::i18n::UiLang::Zh => format!("备份位置：{}", plan.backup_dir),
                    crate::i18n::UiLang::En => format!("Backup: {}", plan.backup_dir),
                };
                let unknown_text = plan
                    .unknown_paths
                    .first()
                    .map_or_else(String::new, |first| match self.lang {
                        crate::i18n::UiLang::Zh => format!("未知内容无法保真，只能另存：{first}"),
                        crate::i18n::UiLang::En => {
                            format!("Unknown metadata cannot be preserved; save as only: {first}")
                        }
                    });
                let unknown_count = match self.lang {
                    crate::i18n::UiLang::Zh => {
                        format!("未知内容 {} 项（只能另存） · ", plan.unknown_paths.len())
                    }
                    crate::i18n::UiLang::En => {
                        format!(
                            "{} unknown item(s), save-as only · ",
                            plan.unknown_paths.len()
                        )
                    }
                };
                let hint = if unknown_text.is_empty() {
                    format!("{unknown_count}{safety}\n{space_text} · {backup_text}")
                } else {
                    format!("{unknown_text}\n{space_text}\n{backup_text}")
                };
                self.draw_text(
                    ctx,
                    &hint,
                    &self.fmt_wrap_sm,
                    RectF::new(
                        dialog.summary_rect.left,
                        dialog.summary_rect.top + 18.0,
                        dialog.summary_rect.right,
                        dialog.summary_rect.bottom,
                    ),
                    &b.text_secondary,
                );
                self.draw_dialog_change_rows(
                    ctx,
                    b,
                    dialog,
                    &plan.rows,
                    &dialog_change_count(plan.rows.len()),
                );
                let cancel_label = i18n::history_dialog_cancel(self.lang);
                self.draw_history_button(
                    ctx,
                    b,
                    dialog.cancel_btn,
                    cancel_label,
                    false,
                    hover == Some(HitTarget::HistoryCancelDialog),
                    true,
                );
                if let Some(alt) = dialog.alt_btn {
                    self.draw_history_button(
                        ctx,
                        b,
                        alt,
                        i18n::history_save_copy_button(self.lang),
                        false,
                        hover == Some(HitTarget::HistorySaveAs),
                        ui.busy.is_none(),
                    );
                }
                let confirm_label = if selected {
                    i18n::history_restore_selected_confirm(self.lang)
                } else if undo {
                    i18n::history_undo_button(self.lang)
                } else {
                    i18n::history_restore_confirm(self.lang)
                };
                self.draw_history_button(
                    ctx,
                    b,
                    dialog.confirm_btn,
                    confirm_label,
                    true,
                    hover == Some(HitTarget::HistoryConfirmRestore),
                    plan.can_replace() && ui.busy.is_none(),
                );
            }
            HistoryDialogKind::Merge => {
                let Some(plan) = &ui.merge_plan else { return };
                self.draw_text(
                    ctx,
                    i18n::history_merge_dialog_title(self.lang),
                    &self.fmt_ui_title,
                    dialog.title_rect,
                    &b.text_primary,
                );
                let subtitle = i18n::history_merge_dialog_target(
                    self.lang,
                    &plan.other_title,
                    &plan.current_title,
                );
                self.draw_text(
                    ctx,
                    &clip_cols(&subtitle, 64),
                    &self.fmt_ui_bold,
                    dialog.subtitle_rect,
                    &b.text_secondary,
                );
                let counts_line = if plan.is_noop {
                    i18n::history_merge_noop(self.lang).to_owned()
                } else {
                    format!(
                        "{}  {}",
                        i18n::history_restore_impact(self.lang),
                        i18n::history_change_summary(self.lang, &plan.counts, true)
                    )
                };
                self.draw_text(
                    ctx,
                    &clip_cols(&counts_line, 68),
                    &self.fmt_ui_bold,
                    RectF::new(
                        dialog.summary_rect.left,
                        dialog.summary_rect.top,
                        dialog.summary_rect.right,
                        dialog.summary_rect.top + 18.0,
                    ),
                    &b.text_primary,
                );
                let conflicts = plan.conflicts.len();
                let hint = if plan.is_noop {
                    i18n::history_merge_noop(self.lang).to_owned()
                } else if conflicts > 0 {
                    i18n::history_merge_conflict_warning(self.lang, conflicts)
                } else {
                    i18n::history_merge_clean_hint(self.lang).to_owned()
                };
                if !plan.is_noop {
                    self.draw_text(
                        ctx,
                        &hint,
                        &self.fmt_wrap_sm,
                        RectF::new(
                            dialog.summary_rect.left,
                            dialog.summary_rect.top + 18.0,
                            dialog.summary_rect.right,
                            dialog.summary_rect.bottom,
                        ),
                        if conflicts > 0 {
                            &b.status_warning
                        } else {
                            &b.text_secondary
                        },
                    );
                }
                self.draw_dialog_change_rows(ctx, b, dialog, &plan.rows, "changes");
                self.draw_history_button(
                    ctx,
                    b,
                    dialog.cancel_btn,
                    if plan.is_noop {
                        i18n::history_dialog_understood(self.lang)
                    } else {
                        i18n::history_dialog_cancel(self.lang)
                    },
                    false,
                    hover == Some(HitTarget::HistoryCancelDialog),
                    true,
                );
                if !plan.is_noop {
                    if conflicts > 0 {
                        self.draw_history_button(
                            ctx,
                            b,
                            dialog.confirm_btn,
                            i18n::history_merge_keep_current(self.lang),
                            true,
                            hover
                                == Some(HitTarget::HistoryConfirmMerge {
                                    policy: core_state::HistoryMergeChoice::KeepCurrent,
                                }),
                            true,
                        );
                        if let Some(alt) = dialog.alt_btn {
                            self.draw_history_button(
                                ctx,
                                b,
                                alt,
                                i18n::history_merge_take_other(self.lang),
                                false,
                                hover == Some(HitTarget::HistoryConfirmDialogAlt),
                                true,
                            );
                        }
                    } else {
                        self.draw_history_button(
                            ctx,
                            b,
                            dialog.confirm_btn,
                            i18n::history_merge_confirm(self.lang),
                            true,
                            hover
                                == Some(HitTarget::HistoryConfirmMerge {
                                    policy: core_state::HistoryMergeChoice::Clean,
                                }),
                            true,
                        );
                    }
                }
            }
            HistoryDialogKind::Gc => {
                let Some(plan) = &ui.gc_plan else { return };
                self.draw_text(
                    ctx,
                    i18n::history_gc_dialog_title(self.lang),
                    &self.fmt_ui_title,
                    dialog.title_rect,
                    &b.text_primary,
                );
                let noop = plan.is_noop();
                let summary_text = if noop {
                    i18n::history_gc_noop(self.lang).to_owned()
                } else {
                    i18n::history_gc_summary(
                        self.lang,
                        plan.snapshots,
                        plan.blobs,
                        &format_size(plan.reclaimable_bytes),
                        plan.cleared_undo_links,
                    )
                };
                self.draw_text(
                    ctx,
                    &summary_text,
                    &self.fmt_wrap_sm,
                    RectF::new(
                        dialog.subtitle_rect.left,
                        dialog.subtitle_rect.top,
                        dialog.subtitle_rect.right,
                        dialog.summary_rect.bottom,
                    ),
                    &b.text_primary,
                );
                if !noop {
                    let safety_text = if plan.forget_undo_links {
                        i18n::history_gc_safety_forget(self.lang)
                    } else {
                        i18n::history_gc_safety(self.lang)
                    };
                    self.draw_text(
                        ctx,
                        safety_text,
                        &self.fmt_wrap_sm,
                        RectF::new(
                            dialog.summary_rect.left,
                            dialog.summary_rect.bottom + 8.0,
                            dialog.summary_rect.right,
                            dialog.confirm_btn.top - 18.0,
                        ),
                        &b.text_secondary,
                    );
                }
                if !noop {
                    if let Some(alt) = dialog.alt_btn {
                        self.draw_history_button(
                            ctx,
                            b,
                            alt,
                            i18n::history_gc_forget_toggle(self.lang, plan.forget_undo_links),
                            false,
                            hover == Some(HitTarget::HistoryToggleGcForgetLinks),
                            true,
                        );
                    }
                }
                self.draw_history_button(
                    ctx,
                    b,
                    dialog.cancel_btn,
                    if noop {
                        i18n::history_dialog_understood(self.lang)
                    } else {
                        i18n::history_dialog_cancel(self.lang)
                    },
                    noop,
                    hover == Some(HitTarget::HistoryCancelDialog),
                    true,
                );
                if !noop {
                    let confirm_hover = hover == Some(HitTarget::HistoryConfirmGc);
                    fill_rr(ctx, dialog.confirm_btn, Radii::SM, &b.status_danger);
                    if confirm_hover {
                        stroke_rr(ctx, dialog.confirm_btn, Radii::SM, &b.text_on_accent, 1.0);
                    }
                    self.draw_text(
                        ctx,
                        i18n::history_gc_confirm(self.lang),
                        &self.fmt_ui_bold,
                        RectF::new(
                            dialog.confirm_btn.left + 4.0,
                            dialog.confirm_btn.top + 1.0,
                            dialog.confirm_btn.right - 4.0,
                            dialog.confirm_btn.bottom - 1.0,
                        ),
                        &b.text_on_accent,
                    );
                }
            }
            HistoryDialogKind::Recovery => {
                let Some(view) = &ui.recovery else { return };
                self.draw_text(
                    ctx,
                    i18n::history_recovery_title(self.lang),
                    &self.fmt_ui_title,
                    dialog.title_rect,
                    &b.text_primary,
                );
                let backup_line = i18n::history_recovery_backup(self.lang, &view.backup_dir);
                self.draw_text(
                    ctx,
                    &clip_cols(&backup_line, 92),
                    &self.fmt_ui_sm,
                    dialog.subtitle_rect,
                    &b.text_secondary,
                );
                let counts_line = i18n::history_recovery_counts(
                    self.lang,
                    view.changes.len(),
                    view.ambiguous.len(),
                    view.errors.len(),
                );
                self.draw_text(
                    ctx,
                    &counts_line,
                    &self.fmt_ui_bold,
                    RectF::new(
                        dialog.summary_rect.left,
                        dialog.summary_rect.top,
                        dialog.summary_rect.right,
                        dialog.summary_rect.top + 18.0,
                    ),
                    &b.text_primary,
                );
                self.draw_text(
                    ctx,
                    i18n::history_recovery_hint(self.lang),
                    &self.fmt_wrap_sm,
                    RectF::new(
                        dialog.summary_rect.left,
                        dialog.summary_rect.top + 18.0,
                        dialog.summary_rect.right,
                        dialog.summary_rect.bottom,
                    ),
                    &b.text_secondary,
                );
                self.draw_dialog_change_rows(ctx, b, dialog, &view.changes, "changes");
                let detail = view
                    .ambiguous
                    .first()
                    .or_else(|| view.errors.first())
                    .cloned()
                    .unwrap_or_default();
                if !detail.is_empty() {
                    self.draw_text(
                        ctx,
                        &clip_cols(&format!("• {detail}"), 94),
                        &self.fmt_ui_sm,
                        RectF::new(
                            dialog.list.left + 8.0,
                            dialog.list.bottom + 2.0,
                            dialog.list.right - 8.0,
                            dialog.confirm_btn.top - 4.0,
                        ),
                        &b.status_warning,
                    );
                }
                let enabled = ui.busy.is_none();
                self.draw_history_button(
                    ctx,
                    b,
                    dialog.cancel_btn,
                    i18n::history_recovery_export(self.lang),
                    true,
                    hover == Some(HitTarget::HistoryRecoveryExport),
                    enabled,
                );
                if let Some(alt) = dialog.alt_btn {
                    self.draw_history_button(
                        ctx,
                        b,
                        alt,
                        i18n::history_recovery_accept(self.lang),
                        false,
                        hover == Some(HitTarget::HistoryRecoveryAccept),
                        enabled,
                    );
                }
                self.draw_history_button(
                    ctx,
                    b,
                    dialog.confirm_btn,
                    i18n::history_recovery_retry(self.lang),
                    false,
                    hover == Some(HitTarget::HistoryRecoveryRetry),
                    enabled,
                );
            }
            HistoryDialogKind::Git => {
                let Some(git) = ui.git.as_ref() else {
                    return;
                };
                self.draw_text(
                    ctx,
                    i18n::history_git_dialog_title(self.lang),
                    &self.fmt_ui_title,
                    dialog.title_rect,
                    &b.text_primary,
                );
                self.draw_text(
                    ctx,
                    &i18n::history_git_dialog_summary(self.lang, git),
                    &self.fmt_ui_sm,
                    dialog.subtitle_rect,
                    &b.text_secondary,
                );
                self.draw_text(
                    ctx,
                    i18n::history_git_dialog_impact(self.lang),
                    &self.fmt_wrap_sm,
                    RectF::new(
                        dialog.subtitle_rect.left,
                        dialog.list.top,
                        dialog.list.right,
                        dialog.confirm_btn.top - 12.0,
                    ),
                    &b.text_secondary,
                );
                let enabled = ui.busy.is_none();
                let can_stage = git.conflicted == 0 && git.unstaged + git.untracked > 0;
                let can_unstage = git.conflicted == 0 && git.staged > 0;
                self.draw_history_button(
                    ctx,
                    b,
                    dialog.cancel_btn,
                    i18n::history_dialog_cancel(self.lang),
                    false,
                    hover == Some(HitTarget::HistoryCancelDialog),
                    enabled,
                );
                if let Some(alt) = dialog.alt_btn {
                    self.draw_history_button(
                        ctx,
                        b,
                        alt,
                        i18n::history_git_unstage_all_button(self.lang),
                        false,
                        hover == Some(HitTarget::HistoryGitUnstageAll),
                        enabled && can_unstage,
                    );
                }
                self.draw_history_button(
                    ctx,
                    b,
                    dialog.confirm_btn,
                    i18n::history_git_stage_all_button(self.lang),
                    true,
                    hover == Some(HitTarget::HistoryGitStageAll),
                    enabled && can_stage,
                );
            }
        }
    }

    fn draw_dialog_change_rows(
        &self,
        ctx: &ID2D1DeviceContext,
        b: &ThemeBrushes,
        dialog: &HistoryDialogLayout,
        rows: &[core_state::HistoryDiffRow],
        _label: &str,
    ) {
        if rows.is_empty() {
            return;
        }
        for (index, row_rect) in &dialog.rows {
            let Some(row) = rows.get(*index) else {
                continue;
            };
            let kind = row.kind.unwrap_or(HistoryDiffKind::Modified);
            let color = diff_brush(b, kind);
            let badge = RectF::new(
                row_rect.left + 4.0,
                row_rect.top + 5.0,
                row_rect.left + 22.0,
                row_rect.bottom - 5.0,
            );
            fill_rr(ctx, badge, Radii::XS, &b.surface_canvas);
            self.draw_text(
                ctx,
                i18n::history_diff_letter(self.lang, kind),
                &self.fmt_ui_center,
                badge,
                color,
            );
            let path_text = match (kind, &row.from_path) {
                (HistoryDiffKind::Renamed, Some(from)) if from != &row.path => {
                    format!("{from}  →  {}", row.path)
                }
                _ => row.path.clone(),
            };
            let size_w = 82.0;
            let cols = (((row_rect.right - row_rect.left - 108.0) / 7.0).floor() as usize).max(8);
            self.draw_text(
                ctx,
                &clip_cols(&path_text, cols),
                &self.fmt_ui,
                RectF::new(
                    row_rect.left + 30.0,
                    row_rect.top,
                    row_rect.right - size_w,
                    row_rect.bottom,
                ),
                &b.text_primary,
            );
            if !row.is_dir {
                if let Some(size) = row.size_after.or(row.size_before) {
                    self.draw_text_tnum(
                        ctx,
                        &format_size(size),
                        &self.fmt_tnum_right,
                        RectF::new(
                            row_rect.right - size_w,
                            row_rect.top,
                            row_rect.right - 4.0,
                            row_rect.bottom,
                        ),
                        &b.text_muted,
                    );
                }
            }
            draw_hline(
                ctx,
                row_rect.left + 4.0,
                row_rect.right - 4.0,
                row_rect.bottom,
                &b.border_subtle,
            );
        }
    }
}

fn dialog_change_count(n: usize) -> String {
    n.to_string()
}

fn diff_brush(b: &ThemeBrushes, kind: HistoryDiffKind) -> &ID2D1SolidColorBrush {
    match kind {
        HistoryDiffKind::Added => &b.status_success,
        HistoryDiffKind::Removed => &b.status_danger,
        HistoryDiffKind::Modified => &b.status_warning,
        HistoryDiffKind::Renamed => &b.accent_primary,
    }
}

fn clip_cols(text: &str, max_cols: usize) -> String {
    if max_cols < 2 {
        return text.chars().take(max_cols).collect();
    }
    let mut used = 0usize;
    let mut out = String::new();
    for ch in text.chars() {
        let width = if ch.is_ascii() { 1 } else { 2 };
        if used + width > max_cols.saturating_sub(1) {
            out.push('…');
            return out;
        }
        out.push(ch);
        used += width;
    }
    out
}

fn fill_circle(
    ctx: &ID2D1DeviceContext,
    cx: f32,
    cy: f32,
    radius: f32,
    brush: &ID2D1SolidColorBrush,
) {
    let ellipse = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
        point: D2D_POINT_2F { x: cx, y: cy },
        radiusX: radius,
        radiusY: radius,
    };
    // SAFETY: Called inside an active Direct2D draw frame.
    unsafe { ctx.FillEllipse(&ellipse, brush) };
}

fn stroke_circle(
    ctx: &ID2D1DeviceContext,
    cx: f32,
    cy: f32,
    radius: f32,
    brush: &ID2D1SolidColorBrush,
    width: f32,
) {
    let ellipse = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
        point: D2D_POINT_2F { x: cx, y: cy },
        radiusX: radius,
        radiusY: radius,
    };
    // SAFETY: Called inside an active Direct2D draw frame.
    unsafe { ctx.DrawEllipse(&ellipse, brush, width, None) };
}

fn draw_curve(
    ctx: &ID2D1DeviceContext,
    start: (f32, f32),
    end: (f32, f32),
    brush: &ID2D1SolidColorBrush,
    width: f32,
) {
    let dx = (end.0 - start.0).abs().max(24.0);
    let c1 = (start.0 + dx * 0.45, start.1);
    let c2 = (end.0 - dx * 0.45, end.1);
    let mut previous = D2D_POINT_2F {
        x: start.0,
        y: start.1,
    };
    for step in 1..=18 {
        let t = step as f32 / 18.0;
        let mt = 1.0 - t;
        let x = mt * mt * mt * start.0
            + 3.0 * mt * mt * t * c1.0
            + 3.0 * mt * t * t * c2.0
            + t * t * t * end.0;
        let y = mt * mt * mt * start.1
            + 3.0 * mt * mt * t * c1.1
            + 3.0 * mt * t * t * c2.1
            + t * t * t * end.1;
        let current = D2D_POINT_2F { x, y };
        // SAFETY: Called inside an active Direct2D draw frame.
        unsafe { ctx.DrawLine(previous, current, brush, width, None) };
        previous = current;
    }
}

fn file_accent_brush<'a>(b: &'a ThemeBrushes, ext: &str) -> &'a ID2D1SolidColorBrush {
    match ext.to_ascii_lowercase().as_str() {
        "rs" | "py" | "ts" | "tsx" | "js" | "json" | "toml" | "yaml" | "yml" | "md" => &b.icon_code,
        "png" | "jpg" | "jpeg" | "webp" | "avif" | "svg" | "psd" | "mp4" | "mkv" => &b.icon_media,
        "zip" | "7z" | "tar" | "gz" | "rar" => &b.icon_archive,
        "pdf" => &b.icon_pdf,
        _ => &b.icon_drive,
    }
}

fn make_fmt(
    factory: &IDWriteFactory,
    family: &str,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
) -> Result<IDWriteTextFormat, PaintError> {
    let fam = HSTRING::from(family);
    let locale = HSTRING::from("");
    // SAFETY: Valid NUL-terminated `HSTRING`s.
    let fmt = unsafe {
        factory.CreateTextFormat(
            &fam,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            &locale,
        )
    }?;
    // SAFETY: Standard DirectWrite layout settings.
    unsafe {
        fmt.SetTextAlignment(align)?;
        fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
        fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
    }
    Ok(fmt)
}

fn make_wrap_fmt(
    factory: &IDWriteFactory,
    family: &str,
    size: f32,
    weight: windows::Win32::Graphics::DirectWrite::DWRITE_FONT_WEIGHT,
    align: windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_ALIGNMENT,
) -> Result<IDWriteTextFormat, PaintError> {
    let fam = HSTRING::from(family);
    let locale = HSTRING::from("");
    // SAFETY: Valid NUL-terminated `HSTRING`s.
    let fmt = unsafe {
        factory.CreateTextFormat(
            &fam,
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            &locale,
        )
    }?;
    // SAFETY: Standard DirectWrite layout settings for explanatory paragraphs.
    unsafe {
        fmt.SetTextAlignment(align)?;
        fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
        fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
    }
    Ok(fmt)
}

fn brush(ctx: &ID2D1DeviceContext, rgba: Rgba) -> Result<ID2D1SolidColorBrush, PaintError> {
    // SAFETY: `ctx` is an initialized Direct2D device context.
    let b = unsafe { ctx.CreateSolidColorBrush(&to_d2d_color(rgba), None) }?;
    Ok(b)
}

fn to_d2d_color(c: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c.r,
        g: c.g,
        b: c.b,
        a: c.a,
    }
}

fn to_d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

fn fill_rect(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    // SAFETY: Called inside an active Direct2D draw frame.
    unsafe { ctx.FillRectangle(&to_d2d_rect(r), brush) };
}

fn fill_rr(ctx: &ID2D1DeviceContext, r: RectF, radius: f32, brush: &ID2D1SolidColorBrush) {
    let rad = radius.min(r.width() * 0.5).min(r.height() * 0.5);
    let rr = D2D1_ROUNDED_RECT {
        rect: to_d2d_rect(r),
        radiusX: rad,
        radiusY: rad,
    };
    // SAFETY: Called inside an active Direct2D draw frame.
    unsafe { ctx.FillRoundedRectangle(&rr, brush) };
}

fn stroke_rr(
    ctx: &ID2D1DeviceContext,
    r: RectF,
    radius: f32,
    brush: &ID2D1SolidColorBrush,
    width: f32,
) {
    let rad = radius.min(r.width() * 0.5).min(r.height() * 0.5);
    let rr = D2D1_ROUNDED_RECT {
        rect: to_d2d_rect(r),
        radiusX: rad,
        radiusY: rad,
    };
    // SAFETY: Called inside an active Direct2D draw frame.
    unsafe { ctx.DrawRoundedRectangle(&rr, brush, width, None) };
}

fn draw_hline(ctx: &ID2D1DeviceContext, x0: f32, x1: f32, y: f32, brush: &ID2D1SolidColorBrush) {
    // SAFETY: Called inside an active Direct2D draw frame.
    unsafe {
        ctx.DrawLine(
            D2D_POINT_2F { x: x0, y },
            D2D_POINT_2F { x: x1, y },
            brush,
            1.0,
            None,
        )
    };
}

fn draw_vline(ctx: &ID2D1DeviceContext, x: f32, y0: f32, y1: f32, brush: &ID2D1SolidColorBrush) {
    // SAFETY: Called inside an active Direct2D draw frame.
    unsafe {
        ctx.DrawLine(
            D2D_POINT_2F { x, y: y0 },
            D2D_POINT_2F { x, y: y1 },
            brush,
            1.0,
            None,
        )
    };
}

/// Extension-preserving middle truncation using CJK-aware display column widths (`DESIGN_SYSTEM.md` §4).
pub fn truncate_preserving_ext(name: &str, max_cols: usize) -> String {
    let char_w = |c: char| -> usize {
        if c.is_ascii() {
            1
        } else {
            2
        }
    };
    let total_cols: usize = name.chars().map(char_w).sum();
    if total_cols <= max_cols || max_cols < 10 {
        return name.to_owned();
    }

    let chars: Vec<char> = name.chars().collect();
    let tail_budget = if let Some(dot_byte) = name.rfind('.') {
        let ext_cols: usize = name[dot_byte..].chars().map(char_w).sum();
        (ext_cols + 4).min(max_cols / 2)
    } else {
        4.min(max_cols / 3)
    };
    let head_budget = max_cols.saturating_sub(tail_budget + 3).max(4);

    let mut head = String::new();
    let mut used = 0usize;
    for &ch in &chars {
        let w = char_w(ch);
        if used + w > head_budget {
            break;
        }
        head.push(ch);
        used += w;
    }

    let mut tail_rev = Vec::new();
    let mut tail_used = 0usize;
    for &ch in chars.iter().rev() {
        let w = char_w(ch);
        if tail_used + w > tail_budget {
            break;
        }
        tail_rev.push(ch);
        tail_used += w;
    }
    tail_rev.reverse();
    let tail: String = tail_rev.into_iter().collect();

    format!("{head}...{tail}")
}

pub fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    const TB: f64 = GB * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.2} TB", b / TB)
    } else if b >= GB {
        format!("{:.1} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn format_thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (idx, ch) in s.chars().enumerate() {
        let rem = s.len() - idx;
        if idx > 0 && rem % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Pure civil-date formatter from UNIX nanoseconds (`YYYY-MM-DD HH:MM`) with zero OS dependency.
pub fn format_unix_ns(ns: i64) -> String {
    let secs = (ns / 1_000_000_000).max(0);
    let days = secs / 86_400;
    let sod = secs % 86_400;
    let hour = sod / 3600;
    let min = (sod % 3600) / 60;

    // Howard Hinnant's civil-from-days algorithm (UTC).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);

    format!("{year:04}-{m:02}-{d:02} {hour:02}:{min:02}")
}
