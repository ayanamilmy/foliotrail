//! Crisp 1.5px-stroke Fluent/Lucide-style vector icons drawn natively with Direct2D.
//!
//! Zero legacy stretched 16px bitmaps, zero missing Unicode glyphs, crystal clear at 100%-200% DPI.

#![cfg(windows)]

use core_model::EntryKind;
use core_state::SidebarIcon;
use windows::Win32::Graphics::Direct2D::Common::{D2D_POINT_2F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_ELLIPSE, D2D1_ROUNDED_RECT,
};

use crate::layout::RectF;

const STROKE: f32 = 1.5;

fn pt(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

fn line(
    ctx: &ID2D1DeviceContext,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    brush: &ID2D1SolidColorBrush,
    w: f32,
) {
    // SAFETY: Caller brackets all icon calls inside `BeginDraw` / `EndDraw`.
    unsafe { ctx.DrawLine(pt(x0, y0), pt(x1, y1), brush, w, None) };
}

pub fn draw_arrow_left(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    line(ctx, cx + 5.0, cy, cx - 5.0, cy, brush, STROKE);
    line(ctx, cx - 5.0, cy, cx - 0.5, cy - 4.5, brush, STROKE);
    line(ctx, cx - 5.0, cy, cx - 0.5, cy + 4.5, brush, STROKE);
}

pub fn draw_arrow_right(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    line(ctx, cx - 5.0, cy, cx + 5.0, cy, brush, STROKE);
    line(ctx, cx + 5.0, cy, cx + 0.5, cy - 4.5, brush, STROKE);
    line(ctx, cx + 5.0, cy, cx + 0.5, cy + 4.5, brush, STROKE);
}

pub fn draw_arrow_up(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    line(ctx, cx, cy + 5.0, cx, cy - 5.0, brush, STROKE);
    line(ctx, cx, cy - 5.0, cx - 4.5, cy - 0.5, brush, STROKE);
    line(ctx, cx, cy - 5.0, cx + 4.5, cy - 0.5, brush, STROKE);
}

pub fn draw_refresh(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    let el = D2D1_ELLIPSE {
        point: pt(cx, cy),
        radiusX: 5.0,
        radiusY: 5.0,
    };
    // SAFETY: Active D2D draw context.
    unsafe { ctx.DrawEllipse(&el, brush, STROKE, None) };
    line(ctx, cx + 2.0, cy - 6.0, cx + 5.5, cy - 3.5, brush, STROKE);
    line(ctx, cx + 5.5, cy - 3.5, cx + 2.5, cy - 1.5, brush, STROKE);
}

pub fn draw_close_x(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush, radius: f32) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    line(
        ctx,
        cx - radius,
        cy - radius,
        cx + radius,
        cy + radius,
        brush,
        STROKE,
    );
    line(
        ctx,
        cx + radius,
        cy - radius,
        cx - radius,
        cy + radius,
        brush,
        STROKE,
    );
}

pub fn draw_plus(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    line(ctx, cx - 4.5, cy, cx + 4.5, cy, brush, STROKE);
    line(ctx, cx, cy - 4.5, cx, cy + 4.5, brush, STROKE);
}

pub fn draw_chevron_right(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    line(ctx, cx - 2.0, cy - 3.5, cx + 2.0, cy, brush, 1.25);
    line(ctx, cx + 2.0, cy, cx - 2.0, cy + 3.5, brush, 1.25);
}

pub fn draw_search(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5 - 1.5;
    let cy = (r.top + r.bottom) * 0.5 - 1.5;
    let el = D2D1_ELLIPSE {
        point: pt(cx, cy),
        radiusX: 4.5,
        radiusY: 4.5,
    };
    // SAFETY: Active D2D draw context.
    unsafe { ctx.DrawEllipse(&el, brush, STROKE, None) };
    line(ctx, cx + 3.2, cy + 3.2, cx + 6.8, cy + 6.8, brush, STROKE);
}

pub fn draw_minimize(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    line(ctx, cx - 5.0, cy, cx + 5.0, cy, brush, 1.2);
}

pub fn draw_maximize(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    let rect = D2D_RECT_F {
        left: cx - 5.0,
        top: cy - 5.0,
        right: cx + 5.0,
        bottom: cy + 5.0,
    };
    // SAFETY: Active D2D draw context.
    unsafe { ctx.DrawRectangle(&rect, brush, 1.2, None) };
}

pub fn draw_sidebar_toggle(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: cx - 6.5,
            top: cy - 5.5,
            right: cx + 6.5,
            bottom: cy + 5.5,
        },
        radiusX: 2.0,
        radiusY: 2.0,
    };
    // SAFETY: Active D2D draw context.
    unsafe { ctx.DrawRoundedRectangle(&rr, brush, STROKE, None) };
    line(ctx, cx - 2.0, cy - 5.5, cx - 2.0, cy + 5.5, brush, STROKE);
}

pub fn draw_split_toggle(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: cx - 6.5,
            top: cy - 5.5,
            right: cx + 6.5,
            bottom: cy + 5.5,
        },
        radiusX: 2.0,
        radiusY: 2.0,
    };
    // SAFETY: Active D2D draw context.
    unsafe { ctx.DrawRoundedRectangle(&rr, brush, STROKE, None) };
    line(ctx, cx, cy - 5.5, cx, cy + 5.5, brush, STROKE);
}

pub fn draw_preview_toggle(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    let rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: cx - 6.5,
            top: cy - 5.5,
            right: cx + 6.5,
            bottom: cy + 5.5,
        },
        radiusX: 2.0,
        radiusY: 2.0,
    };
    // SAFETY: Active D2D draw context.
    unsafe { ctx.DrawRoundedRectangle(&rr, brush, STROKE, None) };
    line(ctx, cx + 2.2, cy - 5.5, cx + 2.2, cy + 5.5, brush, STROKE);
}

pub fn draw_view_mode(
    ctx: &ID2D1DeviceContext,
    r: RectF,
    is_grid: bool,
    brush: &ID2D1SolidColorBrush,
) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    if is_grid {
        for dx in [-4.5f32, 1.0] {
            for dy in [-4.5f32, 1.0] {
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: cx + dx,
                        top: cy + dy,
                        right: cx + dx + 3.8,
                        bottom: cy + dy + 3.8,
                    },
                    radiusX: 1.0,
                    radiusY: 1.0,
                };
                // SAFETY: Active D2D draw context.
                unsafe { ctx.DrawRoundedRectangle(&rr, brush, 1.3, None) };
            }
        }
    } else {
        line(ctx, cx - 6.0, cy - 4.0, cx + 6.0, cy - 4.0, brush, STROKE);
        line(ctx, cx - 6.0, cy, cx + 6.0, cy, brush, STROKE);
        line(ctx, cx - 6.0, cy + 4.0, cx + 6.0, cy + 4.0, brush, STROKE);
    }
}

pub fn draw_theme_icon(
    ctx: &ID2D1DeviceContext,
    r: RectF,
    is_dark: bool,
    brush: &ID2D1SolidColorBrush,
) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    let el = D2D1_ELLIPSE {
        point: pt(cx, cy),
        radiusX: if is_dark { 4.2 } else { 3.5 },
        radiusY: if is_dark { 4.2 } else { 3.5 },
    };
    // SAFETY: Active D2D draw context.
    unsafe { ctx.DrawEllipse(&el, brush, STROKE, None) };
    if !is_dark {
        for (dx, dy) in [(0.0, -6.5), (0.0, 6.5), (-6.5, 0.0), (6.5, 0.0)] {
            line(
                ctx,
                cx + dx * 0.72,
                cy + dy * 0.72,
                cx + dx,
                cy + dy,
                brush,
                1.3,
            );
        }
    }
}

pub fn draw_folder_icon(
    ctx: &ID2D1DeviceContext,
    r: RectF,
    fill: &ID2D1SolidColorBrush,
    stroke: &ID2D1SolidColorBrush,
) {
    let w = r.width().min(r.height());
    let x = (r.left + r.right - w) * 0.5;
    let y = (r.top + r.bottom - w) * 0.5;
    let tab = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x + w * 0.08,
            top: y + w * 0.16,
            right: x + w * 0.48,
            bottom: y + w * 0.38,
        },
        radiusX: 1.5,
        radiusY: 1.5,
    };
    let body = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x + w * 0.08,
            top: y + w * 0.28,
            right: x + w * 0.92,
            bottom: y + w * 0.84,
        },
        radiusX: 2.2,
        radiusY: 2.2,
    };
    // SAFETY: Active D2D draw context.
    unsafe {
        ctx.FillRoundedRectangle(&tab, fill);
        ctx.FillRoundedRectangle(&body, fill);
        ctx.DrawRoundedRectangle(&body, stroke, 1.2, None);
    }
}

pub fn draw_drive_icon(
    ctx: &ID2D1DeviceContext,
    r: RectF,
    brush: &ID2D1SolidColorBrush,
    accent: &ID2D1SolidColorBrush,
) {
    let w = r.width().min(r.height());
    let x = (r.left + r.right - w) * 0.5;
    let y = (r.top + r.bottom - w) * 0.5;
    let body = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x + w * 0.1,
            top: y + w * 0.26,
            right: x + w * 0.9,
            bottom: y + w * 0.74,
        },
        radiusX: 2.2,
        radiusY: 2.2,
    };
    // SAFETY: Active D2D draw context.
    unsafe {
        ctx.DrawRoundedRectangle(&body, brush, 1.4, None);
    }
    line(
        ctx,
        x + w * 0.66,
        y + w * 0.5,
        x + w * 0.76,
        y + w * 0.5,
        accent,
        2.0,
    );
}

#[derive(Debug, Clone, Copy)]
pub struct FileIconBrushes<'a> {
    pub folder_fill: &'a ID2D1SolidColorBrush,
    pub folder_stroke: &'a ID2D1SolidColorBrush,
    pub accent: &'a ID2D1SolidColorBrush,
    pub muted: &'a ID2D1SolidColorBrush,
}

pub fn draw_file_icon(
    ctx: &ID2D1DeviceContext,
    r: RectF,
    kind: EntryKind,
    ext: &str,
    brushes: FileIconBrushes<'_>,
) {
    let FileIconBrushes {
        folder_fill,
        folder_stroke,
        accent,
        muted,
    } = brushes;
    match kind {
        EntryKind::Directory | EntryKind::Junction => {
            draw_folder_icon(ctx, r, folder_fill, folder_stroke);
            return;
        }
        EntryKind::Volume => {
            draw_drive_icon(ctx, r, muted, accent);
            return;
        }
        _ => {}
    }

    let w = r.width().min(r.height());
    let x = (r.left + r.right - w) * 0.5;
    let y = (r.top + r.bottom - w) * 0.5;
    let doc = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x + w * 0.18,
            top: y + w * 0.10,
            right: x + w * 0.82,
            bottom: y + w * 0.90,
        },
        radiusX: 2.0,
        radiusY: 2.0,
    };
    // SAFETY: Active D2D draw context.
    unsafe {
        ctx.DrawRoundedRectangle(&doc, accent, 1.35, None);
    }
    let ext_lower = ext.to_ascii_lowercase();
    if matches!(
        ext_lower.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "svg" | "psd"
    ) {
        // Minimal mountain glyph inside image frame
        line(
            ctx,
            x + w * 0.28,
            y + w * 0.72,
            x + w * 0.46,
            y + w * 0.48,
            accent,
            1.2,
        );
        line(
            ctx,
            x + w * 0.46,
            y + w * 0.48,
            x + w * 0.68,
            y + w * 0.72,
            accent,
            1.2,
        );
    } else {
        line(
            ctx,
            x + w * 0.30,
            y + w * 0.40,
            x + w * 0.70,
            y + w * 0.40,
            muted,
            1.1,
        );
        line(
            ctx,
            x + w * 0.30,
            y + w * 0.56,
            x + w * 0.64,
            y + w * 0.56,
            muted,
            1.1,
        );
        line(
            ctx,
            x + w * 0.30,
            y + w * 0.72,
            x + w * 0.56,
            y + w * 0.72,
            muted,
            1.1,
        );
    }
}

pub fn draw_sidebar_icon(
    ctx: &ID2D1DeviceContext,
    r: RectF,
    icon: SidebarIcon,
    folder_fill: &ID2D1SolidColorBrush,
    folder_stroke: &ID2D1SolidColorBrush,
    primary: &ID2D1SolidColorBrush,
    accent: &ID2D1SolidColorBrush,
) {
    match icon {
        SidebarIcon::Folder | SidebarIcon::Documents => {
            draw_folder_icon(ctx, r, folder_fill, folder_stroke)
        }
        SidebarIcon::Drive | SidebarIcon::RemovableDrive => {
            draw_drive_icon(ctx, r, primary, accent)
        }
        SidebarIcon::Home => {
            let cx = (r.left + r.right) * 0.5;
            let cy = (r.top + r.bottom) * 0.5;
            line(ctx, cx - 6.0, cy, cx, cy - 5.5, primary, STROKE);
            line(ctx, cx, cy - 5.5, cx + 6.0, cy, primary, STROKE);
            line(ctx, cx - 4.0, cy - 0.5, cx - 4.0, cy + 5.5, primary, STROKE);
            line(ctx, cx + 4.0, cy - 0.5, cx + 4.0, cy + 5.5, primary, STROKE);
            line(ctx, cx - 4.0, cy + 5.5, cx + 4.0, cy + 5.5, primary, STROKE);
        }
        SidebarIcon::Downloads => {
            let cx = (r.left + r.right) * 0.5;
            let cy = (r.top + r.bottom) * 0.5;
            line(ctx, cx, cy - 5.5, cx, cy + 3.0, accent, STROKE);
            line(ctx, cx - 3.5, cy, cx, cy + 3.5, accent, STROKE);
            line(ctx, cx + 3.5, cy, cx, cy + 3.5, accent, STROKE);
            line(ctx, cx - 5.5, cy + 5.5, cx + 5.5, cy + 5.5, primary, STROKE);
        }
        SidebarIcon::Desktop | SidebarIcon::Wsl => {
            let cx = (r.left + r.right) * 0.5;
            let cy = (r.top + r.bottom) * 0.5;
            let rr = D2D1_ROUNDED_RECT {
                rect: D2D_RECT_F {
                    left: cx - 6.0,
                    top: cy - 5.0,
                    right: cx + 6.0,
                    bottom: cy + 3.0,
                },
                radiusX: 1.5,
                radiusY: 1.5,
            };
            // SAFETY: Active D2D draw context.
            unsafe { ctx.DrawRoundedRectangle(&rr, primary, 1.35, None) };
            line(ctx, cx - 3.0, cy + 5.5, cx + 3.0, cy + 5.5, primary, STROKE);
        }
        SidebarIcon::Cloud | SidebarIcon::Network => {
            let cx = (r.left + r.right) * 0.5;
            let cy = (r.top + r.bottom) * 0.5;
            let el = D2D1_ELLIPSE {
                point: pt(cx, cy),
                radiusX: 5.5,
                radiusY: 4.0,
            };
            // SAFETY: Active D2D draw context.
            unsafe { ctx.DrawEllipse(&el, accent, 1.35, None) };
        }
        SidebarIcon::RecycleBin => {
            let cx = (r.left + r.right) * 0.5;
            let cy = (r.top + r.bottom) * 0.5;
            line(ctx, cx - 5.5, cy - 4.0, cx + 5.5, cy - 4.0, primary, STROKE);
            line(ctx, cx - 4.0, cy - 4.0, cx - 3.2, cy + 5.5, primary, 1.35);
            line(ctx, cx + 4.0, cy - 4.0, cx + 3.2, cy + 5.5, primary, 1.35);
            line(ctx, cx - 3.2, cy + 5.5, cx + 3.2, cy + 5.5, primary, 1.35);
        }
    }
}

pub fn draw_history_clock(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    let el = D2D1_ELLIPSE {
        point: pt(cx, cy),
        radiusX: 6.0,
        radiusY: 6.0,
    };
    // SAFETY: Active D2D draw context.
    unsafe { ctx.DrawEllipse(&el, brush, STROKE, None) };
    line(ctx, cx, cy - 3.2, cx, cy, brush, 1.5);
    line(ctx, cx, cy, cx + 2.8, cy + 1.3, brush, 1.5);
    line(ctx, cx - 6.0, cy - 3.0, cx - 7.8, cy - 3.0, brush, 1.25);
    line(ctx, cx - 7.8, cy - 3.0, cx - 7.8, cy - 1.2, brush, 1.25);
}

pub fn draw_star(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush, filled: bool) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    let mut points = Vec::with_capacity(10);
    for i in 0..10 {
        let radius = if i % 2 == 0 { 6.2 } else { 2.8 };
        let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        points.push(pt(cx + radius * angle.cos(), cy + radius * angle.sin()));
    }
    for i in 0..10 {
        let a = points[i];
        let b = points[(i + 1) % 10];
        if filled {
            // SAFETY: Active D2D draw context; a bright thick outline plus spokes reads as a
            // filled star at icon size without allocating a Direct2D path geometry.
            unsafe {
                ctx.DrawLine(a, b, brush, 1.8, None);
                ctx.DrawLine(a, pt(cx, cy), brush, 1.2, None);
            }
        } else {
            line(ctx, a.x, a.y, b.x, b.y, brush, 1.3);
        }
    }
}

pub fn draw_undo_arrow(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    line(ctx, cx - 4.0, cy - 3.0, cx + 1.0, cy - 3.0, brush, STROKE);
    line(ctx, cx + 1.0, cy - 3.0, cx + 4.0, cy, brush, STROKE);
    line(ctx, cx + 4.0, cy, cx + 1.0, cy + 3.0, brush, STROKE);
    line(ctx, cx + 1.0, cy + 3.0, cx - 4.0, cy + 3.0, brush, STROKE);
    line(ctx, cx - 4.0, cy - 3.0, cx - 4.0, cy + 3.0, brush, STROKE);
    line(ctx, cx - 4.0, cy - 3.0, cx - 6.0, cy - 3.0, brush, STROKE);
    line(ctx, cx - 4.0, cy + 3.0, cx - 6.0, cy + 3.0, brush, STROKE);
}

pub fn draw_merge_icon(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let cx = (r.left + r.right) * 0.5;
    let cy = (r.top + r.bottom) * 0.5;
    line(ctx, cx - 5.5, cy - 5.0, cx - 5.5, cy - 1.0, brush, STROKE);
    line(ctx, cx - 5.5, cy - 1.0, cx, cy + 2.0, brush, STROKE);
    line(ctx, cx + 5.5, cy - 5.0, cx + 5.5, cy - 1.0, brush, STROKE);
    line(ctx, cx + 5.5, cy - 1.0, cx, cy + 2.0, brush, STROKE);
    line(ctx, cx, cy + 2.0, cx, cy + 5.5, brush, STROKE);
}

pub fn draw_check(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let x = (r.left + r.right) * 0.5;
    let y = (r.top + r.bottom) * 0.5;
    line(ctx, x - 5.0, y, x - 1.0, y + 4.0, brush, 2.0);
    line(ctx, x - 1.0, y + 4.0, x + 5.0, y - 4.0, brush, 2.0);
}
pub fn draw_swap(ctx: &ID2D1DeviceContext, r: RectF, brush: &ID2D1SolidColorBrush) {
    let y = (r.top + r.bottom) * 0.5;
    draw_arrow_right(ctx, RectF::new(r.left, y - 8.0, r.right, y), brush);
    draw_arrow_left(ctx, RectF::new(r.left, y, r.right, y + 8.0), brush);
}
