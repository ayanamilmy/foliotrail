//! Pure geometry and visibility policy for the standalone dialog-assistant window.
//!
//! The Windows host supplies the dialog rectangle, the monitor work area and the
//! foreground owner as plain values. These helpers make placement and visibility
//! decisions independently testable on any host.

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RectI {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectI {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub fn width(self) -> i32 {
        self.right.saturating_sub(self.left).max(0)
    }

    pub fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top).max(0)
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn intersects(self, other: Self) -> bool {
        self.left < other.right
            && other.left < self.right
            && self.top < other.bottom
            && other.top < self.bottom
    }
}

pub const ASSISTANT_WIDTH_DIP: i32 = 420;
pub const ASSISTANT_HEIGHT_DIP: i32 = 700;
pub const ASSISTANT_MIN_WIDTH_DIP: i32 = 420;
pub const ASSISTANT_MIN_HEIGHT_DIP: i32 = 500;
pub const ASSISTANT_GAP_DIP: i32 = 12;

/// Converts DIPs to physical pixels for a per-monitor-DPI-aware window. A defensible
/// fallback of 96 DPI is used instead of dividing by zero.
pub fn scale_dip(dip: i32, dpi: u32) -> i32 {
    let factor = f64::from(dpi.max(72)) / 96.0;
    ((f64::from(dip) * factor).round() as i32).max(1)
}

pub fn minimum_size(dpi: u32) -> (i32, i32) {
    (
        scale_dip(ASSISTANT_MIN_WIDTH_DIP, dpi),
        scale_dip(ASSISTANT_MIN_HEIGHT_DIP, dpi),
    )
}

pub fn default_size(dpi: u32) -> (i32, i32) {
    (
        scale_dip(ASSISTANT_WIDTH_DIP, dpi),
        scale_dip(ASSISTANT_HEIGHT_DIP, dpi),
    )
}

/// Places the assistant next to `dialog`, preferring the right side, then left, below
/// and above. The result is always clamped into `work`; if no side has room the window
/// still stays inside the work area (the caller can rely on it not going off-screen).
pub fn place_adjacent(dialog: RectI, desired: (i32, i32), work: RectI, gap: i32) -> RectI {
    let work_width = work.width().max(1);
    let work_height = work.height().max(1);
    let width = desired.0.clamp(1, work_width);
    let height = desired.1.clamp(1, work_height);
    let gap = gap.max(0);

    let right_x = dialog.right.saturating_add(gap);
    let left_x = dialog.left.saturating_sub(gap).saturating_sub(width);
    let below_y = dialog.bottom.saturating_add(gap);
    let above_y = dialog.top.saturating_sub(gap).saturating_sub(height);

    let fits_right = right_x.saturating_add(width) <= work.right;
    let fits_left = left_x >= work.left;
    let fits_below = below_y.saturating_add(height) <= work.bottom;
    let fits_above = above_y >= work.top;

    let (x, y) = if fits_right {
        (right_x, dialog.top)
    } else if fits_left {
        (left_x, dialog.top)
    } else if fits_below {
        (dialog.left, below_y)
    } else if fits_above {
        (dialog.left, above_y)
    } else {
        // No side is wide enough: keep the window on the side with more free room and
        // clamp it; being on-screen inside the work area takes priority over overlap.
        let right_room = work.right.saturating_sub(dialog.right);
        let left_room = dialog.left.saturating_sub(work.left);
        if right_room >= left_room {
            (right_x, work.top)
        } else {
            (left_x, work.top)
        }
    };

    let max_x = work.right.saturating_sub(width).max(work.left);
    let max_y = work.bottom.saturating_sub(height).max(work.top);
    let x = x.clamp(work.left, max_x);
    let y = y.clamp(work.top, max_y);
    RectI::new(x, y, x + width, y + height)
}

/// The floating window is shown only while the panel is open, the bound dialog is not
/// minimised, and the foreground belongs to the dialog, the assistant or FolioTrail's
/// main window. This prevents a topmost companion from covering unrelated applications.
pub fn should_show(
    open: bool,
    target_minimized: bool,
    foreground_is_owner_dialog_or_host: bool,
) -> bool {
    open && !target_minimized && foreground_is_owner_dialog_or_host
}

/// A cheap way to detect that the bound dialog moved/resized between timer ticks.
pub fn rect_changed(previous: Option<(i32, i32, i32, i32)>, current: RectI) -> bool {
    previous != Some((current.left, current.top, current.right, current.bottom))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work() -> RectI {
        RectI::new(0, 0, 1920, 1080)
    }

    fn dialog() -> RectI {
        RectI::new(600, 200, 1100, 800)
    }

    #[test]
    fn minimum_track_size_preserves_compact_controls() {
        assert_eq!(minimum_size(96), (420, 500));
        assert_eq!(minimum_size(144), (630, 750));
        for dpi in [96, 120, 144, 192] {
            let min = minimum_size(dpi);
            let default = default_size(dpi);
            assert!(default.0 >= min.0 && default.1 >= min.1);
        }
    }

    #[test]
    fn prefers_right_side_and_clamps_into_work_area() {
        let placed = place_adjacent(dialog(), (420, 700), work(), 12);
        assert_eq!(placed.left, 1112);
        assert_eq!(placed.top, 200);
        assert_eq!(placed.width(), 420);
        assert_eq!(placed.height(), 700);
        assert!(!placed.intersects(dialog()));
        assert!(placed.left >= 0 && placed.right <= 1920);
        assert!(placed.top >= 0 && placed.bottom <= 1080);
    }

    #[test]
    fn falls_back_to_left_below_and_above() {
        let right_edge = RectI::new(1500, 200, 1900, 800);
        let placed = place_adjacent(right_edge, (420, 700), work(), 12);
        assert_eq!(placed.right + 12, right_edge.left);
        assert_eq!(placed.top, 200);
        assert!(!placed.intersects(right_edge));

        let wide = RectI::new(200, 100, 1700, 900);
        let placed = place_adjacent(wide, (420, 700), RectI::new(0, 0, 1920, 1700), 12);
        assert_eq!(placed.top, 912);
        assert_eq!(placed.left, 200);

        let wide_low = RectI::new(200, 650, 1700, 1400);
        let placed = place_adjacent(wide_low, (420, 500), RectI::new(0, 0, 1920, 1500), 12);
        assert_eq!(placed.bottom + 12, wide_low.top);
    }

    #[test]
    fn keeps_negative_origin_multimonitor_areas_and_tiny_areas_on_screen() {
        let left_monitor = RectI::new(-1920, 0, 0, 1080);
        let placed = place_adjacent(
            RectI::new(-1500, 120, -800, 700),
            (480, 640),
            left_monitor,
            16,
        );
        assert!(placed.left >= -1920 && placed.right <= 0);
        assert!(placed.top >= 0 && placed.bottom <= 1080);
        assert_eq!(placed.left, -784);
        assert!(!placed.intersects(RectI::new(-1500, 120, -800, 700)));

        let tiny = RectI::new(10, 10, 100, 80);
        let placed = place_adjacent(RectI::new(0, 0, 500, 400), (1000, 900), tiny, 12);
        assert_eq!(
            placed,
            RectI::new(10, 10, 100, 80),
            "a too-small work area still bounds the window"
        );
    }

    #[test]
    fn dpi_scaling_and_visibility_policy() {
        assert_eq!(default_size(96), (420, 700));
        assert_eq!(default_size(144), (630, 1050));
        assert!(scale_dip(10, 0) >= 1);
        assert!(should_show(true, false, true));
        assert!(!should_show(false, false, true));
        assert!(!should_show(true, true, true));
        assert!(!should_show(true, false, false));
        assert!(should_show(true, false, true));
        let moved = RectI::new(1, 2, 3, 4);
        assert!(rect_changed(None, moved));
        assert!(!rect_changed(Some((1, 2, 3, 4)), moved));
        assert!(rect_changed(Some((1, 2, 3, 4)), RectI::new(1, 2, 3, 5)));
    }
}
