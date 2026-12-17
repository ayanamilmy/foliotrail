use core_model::VfsPath;
use windows::Win32::{
    Foundation::{HWND, POINT, WPARAM},
    System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard},
    UI::Shell::{DragAcceptFiles, DragFinish, DragQueryFileW, DragQueryPoint, HDROP},
};
struct Owned(HDROP);
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: WM_DROPFILES transfers exactly one HDROP to this guard.
        unsafe { DragFinish(self.0) }
    }
}
pub fn enable(hwnd: HWND) {
    // SAFETY: called from WM_CREATE for this window only.
    unsafe { DragAcceptFiles(hwnd, true) }
}
fn paths(handle: HDROP) -> Option<Vec<VfsPath>> {
    // SAFETY: caller holds the drop or clipboard guard, slices include the terminator.
    unsafe {
        let count = DragQueryFileW(handle, u32::MAX, None);
        if !(1..=10000).contains(&count) {
            return None;
        }
        let mut budget = 2_000_000usize;
        (0..count)
            .map(|i| {
                let n = DragQueryFileW(handle, i, None);
                if !(1..=32767).contains(&n) {
                    return None;
                }
                budget = budget.checked_sub(n as usize)?;
                let mut buf = vec![0; n as usize + 1];
                if DragQueryFileW(handle, i, Some(&mut buf)) != n {
                    return None;
                }
                let s = String::from_utf16(&buf[..n as usize]).ok()?;
                if !std::path::Path::new(&s).is_absolute()
                    || s.starts_with(r"\\.\")
                    || s.starts_with(r"\\?\")
                {
                    return None;
                }
                Some(VfsPath::from_raw(&s))
            })
            .collect()
    }
}
pub fn receive(param: WPARAM) -> Option<(POINT, Vec<VfsPath>)> {
    let guard = Owned(HDROP(param.0 as _));
    let mut point = POINT::default();
    // SAFETY: guard lives until after both queries. Ignore nonclient drops.
    if !unsafe { DragQueryPoint(guard.0, &mut point) }.as_bool() {
        return None;
    }
    Some((point, paths(guard.0)?))
}
struct Clipboard;
impl Drop for Clipboard {
    fn drop(&mut self) {
        // SAFETY: constructed only following successful OpenClipboard.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}
pub fn clipboard_files() -> Option<Vec<VfsPath>> {
    // SAFETY: read-only access. The OS owns the handle for the lifetime of this guard.
    unsafe {
        OpenClipboard(None).ok()?;
        let _guard = Clipboard;
        paths(HDROP(GetClipboardData(15).ok()?.0))
    }
}
