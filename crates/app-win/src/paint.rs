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
    FocusTarget, InlineRenameState, PaneViewModel, SidebarSection, ToastLevel, ToastMessage,
    ViewMode, ViewModel,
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
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_TEXT_RANGE, DWRITE_WORD_WRAPPING_NO_WRAP,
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

        let ui_font = "Segoe UI Variable Text";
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
            "Consolas",
            11.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_TEXT_ALIGNMENT_LEADING,
        )?;

        Ok(Self {
            dwrite,
            typography_tnum,
            fmt_ui,
            fmt_ui_sm,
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
        let est_w = (toast_text.chars().count() as f32 * 9.0 + 44.0).clamp(200.0, 560.0);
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
