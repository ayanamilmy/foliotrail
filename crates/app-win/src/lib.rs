//! Shared layout, vector icon, and Direct2D scene rendering library for `app-win` and `ui-gallery`.

pub mod assistant_layout;
pub mod assistant_window;
pub mod compare_layout;
pub mod history_layout;
pub mod i18n;
pub mod layout;

#[cfg(windows)]
pub mod icons;
#[cfg(windows)]
pub mod paint;
