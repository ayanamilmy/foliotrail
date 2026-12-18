//! STA-only outbound copy. Shell providers and COM objects stay in this process.
use std::{io, path::PathBuf};
use windows::{
    core::HSTRING,
    Win32::{
        System::{
            Com::IDataObject,
            Ole::{OleInitialize, OleUninitialize, DROPEFFECT_COPY},
        },
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON},
            Shell::{
                BHID_DataObject, Common::ITEMIDLIST, ILFree, SHCreateShellItemArrayFromIDLists,
                SHDoDragDrop, SHParseDisplayName,
            },
        },
    },
};
struct Apartment(std::marker::PhantomData<std::rc::Rc<()>>);
impl Apartment {
    fn enter() -> windows::core::Result<Self> {
        // SAFETY: the single-use host thread is not otherwise COM-initialized.
        unsafe { OleInitialize(None) }?;
        Ok(Self(std::marker::PhantomData))
    }
    fn object(&self, paths: &[PathBuf]) -> Result<IDataObject, Box<dyn std::error::Error>> {
        if !(1..=10000).contains(&paths.len()) {
            return Err(io::Error::other("empty or excessive drag").into());
        }
        let mut ids = Vec::new();
        for p in paths {
            if !p.is_absolute() || p.to_string_lossy().contains('\0') {
                return Err(io::Error::other("invalid shell path").into());
            }
            let text = HSTRING::from(p.as_os_str());
            let mut raw = std::ptr::null_mut();
            // SAFETY: NUL-terminated string and valid out pointer. No binding context is shared.
            unsafe { SHParseDisplayName(&text, None, &mut raw, 0, None) }?;
            if raw.is_null() {
                return Err(io::Error::other("no shell identity").into());
            }
            ids.push(Pidl(raw));
        }
        let ptrs = ids.iter().map(|id| id.0.cast_const()).collect::<Vec<_>>();
        // SAFETY: all PIDLs remain alive through binding. The returned object owns its COM reference.
        let items = unsafe { SHCreateShellItemArrayFromIDLists(&ptrs) }?;
        // SAFETY: standard data-object handler and matching requested interface, on the creating STA.
        Ok(unsafe { items.BindToHandler(None, &BHID_DataObject) }?)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: exactly one successful OleInitialize on this same thread.
        unsafe { OleUninitialize() }
    }
}
struct Pidl(*mut ITEMIDLIST);
impl Drop for Pidl {
    fn drop(&mut self) {
        // SAFETY: unique PIDL allocated by SHParseDisplayName.
        unsafe { ILFree(Some(self.0)) }
    }
}
pub(super) fn start(paths: &[PathBuf]) -> Result<(), Box<dyn std::error::Error>> {
    let apt = Apartment::enter()?;
    let data = apt.object(paths)?;
    // SAFETY: only sample button state. Abort a delayed IPC request after release.
    if unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } >= 0 {
        return Err(io::Error::other("drag ended before shell was ready").into());
    }
    // SAFETY: COM object stays on this STA during the shell modal loop. Never offer move.
    let _ = unsafe { SHDoDragDrop(None, &data, None, DROPEFFECT_COPY) }?;
    Ok(())
}
#[test]
fn unicode_drag_object_advertises_hdrop() -> Result<(), Box<dyn std::error::Error>> {
    use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("报告.txt");
    std::fs::write(&path, b"example")?;
    let apt = Apartment::enter()?;
    assert!(apt.object(&[]).is_err());
    let data = apt.object(&[path])?;
    let fmt = FORMATETC {
        cfFormat: 15,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    };
    // SAFETY: immutable initialized descriptor and a live same-apartment IDataObject.
    unsafe { data.QueryGetData(&fmt) }.ok()?;
    Ok(())
}
