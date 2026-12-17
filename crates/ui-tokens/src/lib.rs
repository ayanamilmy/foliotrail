#![forbid(unsafe_code)]

//! Authoritative semantic Design Tokens for FolioTrail (`DESIGN_SYSTEM.md`).
//!
//! Hard invariants:
//! - ZERO OS dependencies (`windows`, `std::fs`, `tokio` are strictly forbidden).
//! - Shared identically between Phase 1 (Windows Direct2D/Mica) and Phase 2 (macOS AppKit).
//! - UI rendering code MUST consume `ThemeTokens` rather than hardcoding colors or arbitrary spacings.

/// Active theme polarity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

impl ThemeMode {
    pub const fn toggled(self) -> Self {
        match self {
            Self::Dark => Self::Light,
            Self::Light => Self::Dark,
        }
    }
}

/// Linearized sRGB 0.0..=1.0 color representation consumed by platform renderers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const fn from_u8(r: u8, g: u8, b: u8, a: f32) -> Self {
        Self {
            r: r as f32 / 255.0,
            g: g as f32 / 255.0,
            b: b as f32 / 255.0,
            a,
        }
    }

    pub const fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }
}

/// Semantic color tokens defined in `DESIGN_SYSTEM.md` §3.1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorTokens {
    /// Window Mica fallback / titlebar & sidebar base.
    pub surface_backdrop: Rgba,
    /// Main file list card background over Mica.
    pub surface_canvas: Rgba,
    /// Subtle alternating surface / inset input fill.
    pub surface_input: Rgba,
    /// Floating overlays: context menus, command palette, transfer drawer, tooltips.
    pub surface_elevated: Rgba,
    /// Row / button hover fill.
    pub surface_hover: Rgba,
    /// Focused pane selection fill.
    pub surface_selected: Rgba,
    /// Inactive split-pane selection fill (visibly dimmed to prevent wrong-pane accidents).
    pub surface_selected_unfocused: Rgba,
    /// Pane hairlines, input outlines (`1px`).
    pub border_subtle: Rgba,
    /// Focused input, active tab, elevated card border.
    pub border_strong: Rgba,
    /// Filenames, primary labels.
    pub text_primary: Rgba,
    /// File size, modified date, metadata.
    pub text_secondary: Rgba,
    /// Disabled nav buttons, offline drives.
    pub text_muted: Rgba,
    /// Active focus ring, primary CTA, active tab indicator.
    pub accent_primary: Rgba,
    /// Synced badge, completed transfer.
    pub status_success: Rgba,
    /// Disk >85%, locked file warning.
    pub status_warning: Rgba,
    /// Permanent delete, disk >95%, error state, window close hover.
    pub status_danger: Rgba,
    /// Semantic icon colors (folder, code, media, archive, document).
    pub icon_folder: Rgba,
    pub icon_code: Rgba,
    pub icon_media: Rgba,
    pub icon_archive: Rgba,
    pub icon_pdf: Rgba,
    pub icon_drive: Rgba,
    /// Drop-shadow tint for floating overlays.
    pub shadow_overlay: Rgba,
    /// Text drawn on top of solid accent/danger buttons.
    pub text_on_accent: Rgba,
}

/// Strict 4px spatial scale (`DESIGN_SYSTEM.md` §3.2).
#[derive(Debug, Clone, Copy)]
pub struct Spacing;

impl Spacing {
    pub const S2: f32 = 2.0;
    pub const S4: f32 = 4.0;
    pub const S8: f32 = 8.0;
    pub const S12: f32 = 12.0;
    pub const S16: f32 = 16.0;
    pub const S24: f32 = 24.0;
}

/// Corner radii tokens (`DESIGN_SYSTEM.md` §3.2).
#[derive(Debug, Clone, Copy)]
pub struct Radii;

impl Radii {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 6.0;
    pub const MD: f32 = 8.0;
    pub const PILL: f32 = 999.0;
}

/// User-selectable row density presets (`DESIGN_SYSTEM.md` §3.2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum RowDensity {
    Compact,
    #[default]
    Default,
    Comfortable,
}

impl RowDensity {
    pub const fn row_height(self) -> f32 {
        match self {
            Self::Compact => 26.0,
            Self::Default => 32.0,
            Self::Comfortable => 38.0,
        }
    }

    pub const fn icon_size(self) -> f32 {
        match self {
            Self::Compact => 16.0,
            Self::Default => 18.0,
            Self::Comfortable => 20.0,
        }
    }

    pub const fn font_size(self) -> f32 {
        match self {
            Self::Compact => 12.5,
            Self::Default => 13.0,
            Self::Comfortable => 14.0,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Default => "Default",
            Self::Comfortable => "Comfortable",
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::Compact => Self::Default,
            Self::Default => Self::Comfortable,
            Self::Comfortable => Self::Compact,
        }
    }
}

/// Fixed mandatory desktop chrome metrics at 100% DPI (`DESIGN_SYSTEM.md` §1).
#[derive(Debug, Clone, Copy)]
pub struct ChromeMetrics;

impl ChromeMetrics {
    pub const TITLEBAR_HEIGHT: f32 = 40.0;
    pub const TOOLBAR_HEIGHT: f32 = 40.0;
    pub const PANE_TAB_HEIGHT: f32 = 32.0;
    pub const COLUMN_HEADER_HEIGHT: f32 = 30.0;
    pub const STATUS_BAR_HEIGHT: f32 = 28.0;
    pub const SIDEBAR_DEFAULT_WIDTH: f32 = 220.0;
    pub const SIDEBAR_MIN_WIDTH: f32 = 160.0;
    pub const SIDEBAR_MAX_WIDTH: f32 = 360.0;
    pub const PREVIEW_PANE_WIDTH: f32 = 276.0;
    pub const DIVIDER_WIDTH: f32 = 4.0;
    pub const SCROLLBAR_WIDTH: f32 = 10.0;
    pub const WINDOW_BTN_WIDTH: f32 = 46.0;
    pub const GRID_TILE_WIDTH: f32 = 136.0;
    pub const GRID_TILE_HEIGHT: f32 = 148.0;
    pub const GRID_GAP: f32 = 12.0;
    pub const STORAGE_BAR_HEIGHT: f32 = 3.0;
}

/// Complete resolved theme token bundle.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThemeTokens {
    pub mode: ThemeMode,
    pub colors: ColorTokens,
}

impl ThemeTokens {
    pub const fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self::dark(),
            ThemeMode::Light => Self::light(),
        }
    }

    pub const fn dark() -> Self {
        Self {
            mode: ThemeMode::Dark,
            colors: ColorTokens {
                surface_backdrop: Rgba::from_u8(20, 21, 24, 1.0),
                surface_canvas: Rgba::from_u8(28, 28, 30, 0.88),
                surface_input: Rgba::from_u8(36, 37, 42, 0.92),
                surface_elevated: Rgba::from_u8(37, 37, 40, 0.98),
                surface_hover: Rgba::from_u8(255, 255, 255, 0.06),
                surface_selected: Rgba::from_u8(96, 165, 250, 0.22),
                surface_selected_unfocused: Rgba::from_u8(255, 255, 255, 0.09),
                border_subtle: Rgba::from_u8(255, 255, 255, 0.08),
                border_strong: Rgba::from_u8(255, 255, 255, 0.16),
                text_primary: Rgba::from_u8(243, 244, 246, 1.0),
                text_secondary: Rgba::from_u8(156, 163, 175, 1.0),
                text_muted: Rgba::from_u8(107, 114, 128, 1.0),
                accent_primary: Rgba::from_u8(96, 165, 250, 1.0),
                status_success: Rgba::from_u8(52, 211, 153, 1.0),
                status_warning: Rgba::from_u8(251, 191, 36, 1.0),
                status_danger: Rgba::from_u8(248, 113, 113, 1.0),
                icon_folder: Rgba::from_u8(245, 196, 81, 1.0),
                icon_code: Rgba::from_u8(96, 165, 250, 1.0),
                icon_media: Rgba::from_u8(192, 132, 252, 1.0),
                icon_archive: Rgba::from_u8(251, 146, 60, 1.0),
                icon_pdf: Rgba::from_u8(248, 113, 113, 1.0),
                icon_drive: Rgba::from_u8(148, 163, 184, 1.0),
                shadow_overlay: Rgba::from_u8(0, 0, 0, 0.42),
                text_on_accent: Rgba::from_u8(255, 255, 255, 1.0),
            },
        }
    }

    pub const fn light() -> Self {
        Self {
            mode: ThemeMode::Light,
            colors: ColorTokens {
                surface_backdrop: Rgba::from_u8(240, 242, 246, 1.0),
                surface_canvas: Rgba::from_u8(255, 255, 255, 0.90),
                surface_input: Rgba::from_u8(243, 244, 246, 0.95),
                surface_elevated: Rgba::from_u8(255, 255, 255, 0.98),
                surface_hover: Rgba::from_u8(0, 0, 0, 0.04),
                surface_selected: Rgba::from_u8(37, 99, 235, 0.14),
                surface_selected_unfocused: Rgba::from_u8(0, 0, 0, 0.07),
                border_subtle: Rgba::from_u8(0, 0, 0, 0.08),
                border_strong: Rgba::from_u8(0, 0, 0, 0.16),
                text_primary: Rgba::from_u8(17, 24, 39, 1.0),
                text_secondary: Rgba::from_u8(75, 85, 99, 1.0),
                text_muted: Rgba::from_u8(156, 163, 175, 1.0),
                accent_primary: Rgba::from_u8(37, 99, 235, 1.0),
                status_success: Rgba::from_u8(5, 150, 105, 1.0),
                status_warning: Rgba::from_u8(217, 119, 6, 1.0),
                status_danger: Rgba::from_u8(220, 38, 38, 1.0),
                icon_folder: Rgba::from_u8(217, 155, 18, 1.0),
                icon_code: Rgba::from_u8(37, 99, 235, 1.0),
                icon_media: Rgba::from_u8(147, 51, 234, 1.0),
                icon_archive: Rgba::from_u8(234, 88, 12, 1.0),
                icon_pdf: Rgba::from_u8(220, 38, 38, 1.0),
                icon_drive: Rgba::from_u8(100, 116, 139, 1.0),
                shadow_overlay: Rgba::from_u8(15, 23, 42, 0.16),
                text_on_accent: Rgba::from_u8(255, 255, 255, 1.0),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_density_presets_match_design_system() {
        assert_eq!(RowDensity::Compact.row_height(), 26.0);
        assert_eq!(RowDensity::Default.row_height(), 32.0);
        assert_eq!(RowDensity::Comfortable.row_height(), 38.0);
        assert_eq!(RowDensity::Compact.next(), RowDensity::Default);
    }

    #[test]
    fn dark_and_light_tokens_have_distinct_focused_and_unfocused_selection() {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let t = ThemeTokens::for_mode(mode);
            assert_ne!(
                t.colors.surface_selected,
                t.colors.surface_selected_unfocused
            );
            assert_ne!(t.colors.text_primary, t.colors.text_muted);
        }
    }
}
