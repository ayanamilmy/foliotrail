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

fn drop_payload(items: &[VfsPath]) -> Option<Vec<u16>> {
    if !(1..=10000).contains(&items.len()) {
        return None;
    }
    // DROPFILES with pFiles = sizeof(DROPFILES), fWide = TRUE.
    let mut buf = vec![20, 0, 0, 0, 0, 0, 0, 0, 1, 0];
    for item in items {
        let name = item.to_platform_display(true);
        if item.is_virtual()
            || !std::path::Path::new(&name).is_absolute()
            || name.contains('\0')
            || name.starts_with(r"\\.\")
            || name.starts_with(r"\\?\")
        {
            return None;
        }
        let n = name.encode_utf16().count();
        if n > 32767 || buf.len() + n > 2_000_000 {
            return None;
        }
        buf.extend(name.encode_utf16());
        buf.push(0);
    }
    buf.push(0);
    Some(buf)
}
struct Block(windows::Win32::Foundation::HGLOBAL);
impl Drop for Block {
    fn drop(&mut self) {
        // SAFETY: this guard only owns allocations not transferred to the clipboard.
        unsafe {
            let _ = windows::Win32::Foundation::GlobalFree(self.0);
        }
    }
}
pub fn sequence() -> u32 {
    // SAFETY: no inputs or retained resources.
    unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() }
}
pub fn export_files(hwnd: HWND, items: &[VfsPath]) -> Option<u32> {
    use windows::Win32::{
        Foundation::HANDLE,
        System::{
            DataExchange::{EmptyClipboard, SetClipboardData},
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        },
    };
    let buf = drop_payload(items)?;
    // SAFETY: allocation matches all code units, locked until copied. After
    // SetClipboardData succeeds Windows owns the unlocked block.
    unsafe {
        let mem = Block(GlobalAlloc(GMEM_MOVEABLE, buf.len() * 2).ok()?);
        let ptr = GlobalLock(mem.0);
        if ptr.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(buf.as_ptr(), ptr.cast(), buf.len());
        let _ = GlobalUnlock(mem.0);
        OpenClipboard(hwnd).ok()?;
        let _guard = Clipboard;
        EmptyClipboard().ok()?;
        SetClipboardData(15, HANDLE(mem.0 .0)).ok()?;
        std::mem::forget(mem);
        Some(sequence())
    }
}
#[test]
fn unicode_drop_list() {
    let name = r"C:\临时\字😀.txt";
    let buf = drop_payload(&[VfsPath::from_raw(name)]).unwrap_or_default();
    assert_eq!(buf[0], 20);
    assert_eq!(&buf[buf.len() - 2..], &[0, 0]);
    assert_eq!(String::from_utf16_lossy(&buf[10..buf.len() - 2]), name);
    assert!(drop_payload(&[]).is_none());
}
