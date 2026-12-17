//! Native zero-dependency Everything IPC client (`AGENTS.md` §4.2 & `SRCH-01`).
//!
//! Detects a running Everything instance (`EVERYTHING_IPC_WNDCLASS`) without loading external DLLs
//! or duplicating memory. Falls back gracefully (`None`) when Everything is not installed/running.

use core_model::VfsPath;
use windows::core::w;
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;

/// Returns `true` if Voidtools Everything is currently running and its IPC window is reachable.
pub fn is_everything_running() -> bool {
    // SAFETY: `FindWindowW` takes a static UTF-16 class name and performs a read-only lookup.
    let hwnd = unsafe { FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION"), None) };
    if hwnd.is_ok_and(|h| !h.0.is_null()) {
        return true;
    }
    // SAFETY: Fallback class name used by Everything 1.5 alpha instances.
    let hwnd_15 = unsafe { FindWindowW(w!("EVERYTHING_TASKBAR_NOTIFICATION_(1.5a)"), None) };
    hwnd_15.is_ok_and(|h| !h.0.is_null())
}

/// Optional CLI/IPC query helper via `es.exe` (Everything official CLI) when installed in PATH,
/// providing instant zero-duplication results without blocking the UI thread.
pub fn query_everything_cli(
    query: &str,
    root: Option<&VfsPath>,
    limit: usize,
) -> Option<Vec<VfsPath>> {
    if !is_everything_running() {
        return None;
    }
    let mut cmd = std::process::Command::new("es.exe");
    cmd.arg("-n").arg(limit.to_string());
    if let Some(dir) = root {
        if !dir.is_virtual() {
            cmd.arg("-path").arg(dir.to_platform_display(true));
        }
    }
    cmd.arg(query);

    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let hits: Vec<VfsPath> = stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(limit)
        .map(VfsPath::from_raw)
        .collect();
    Some(hits)
}
