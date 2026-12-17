use os_win::ipc::Reply;
use std::{io, path::Path};
use windows::{
    core::{HSTRING, PCSTR, PCWSTR, PSTR},
    Win32::{
        System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};
struct Sta;
impl Drop for Sta {
    fn drop(&mut self) {
        // SAFETY: one successful apartment initialization, released on its originating thread.
        unsafe { CoUninitialize() }
    }
}
struct Menu(HMENU);
impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: CreatePopupMenu returned this unique handle; it was never installed on a window.
        let _ = unsafe { DestroyMenu(self.0) };
    }
}
pub(super) fn query(
    path: &Path,
    invoke: Option<&str>,
) -> Result<Reply, Box<dyn std::error::Error>> {
    if !path.is_absolute() || path.to_string_lossy().contains('\0') {
        return Err(io::Error::other("invalid path").into());
    }
    // SAFETY: this disposable process has one STA. All COM objects are dropped before the guard.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
    }
    let _guard = Sta;
    let wide = HSTRING::from(path.as_os_str());
    let mut actions = Vec::new();
    // SAFETY: path and menu are owned for the full synchronous COM calls. All output buffers
    // are sized in UTF-16 units. Menu offsets are range-checked before invoking any command.
    unsafe {
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)?;
        let ctx: IContextMenu = item.BindToHandler(None, &BHID_SFUIObject)?;
        let menu = Menu(CreatePopupMenu()?);
        ctx.QueryContextMenu(
            menu.0,
            0,
            1,
            4096,
            CMF_ASYNCVERBSTATE | CMF_OPTIMIZEFORINVOKE,
        )?;
        for pos in 0..GetMenuItemCount(menu.0).clamp(0, 128) as u32 {
            let id = GetMenuItemID(menu.0, pos as i32);
            if !(1..=4096).contains(&id) {
                continue;
            }
            let mut label = [0u16; 256];
            let n = GetMenuStringW(menu.0, pos, Some(&mut label), MF_BYPOSITION);
            if n <= 0 {
                continue;
            }
            let mut verb = [0u16; 256];
            if ctx
                .GetCommandString(
                    (id - 1) as usize,
                    GCS_VERBW,
                    None,
                    PSTR(verb.as_mut_ptr().cast()),
                    256,
                )
                .is_err()
            {
                continue;
            }
            let len = verb.iter().position(|c| *c == 0).unwrap_or(256);
            let key = String::from_utf16_lossy(&verb[..len]).to_ascii_lowercase();
            if key.is_empty()
                || matches!(
                    key.as_str(),
                    "delete"
                        | "rename"
                        | "cut"
                        | "copy"
                        | "paste"
                        | "open"
                        | "properties"
                        | "runas"
                        | "link"
                        | "pintohome"
                )
            {
                continue;
            }
            if invoke == Some(&key) {
                ctx.InvokeCommand(&CMINVOKECOMMANDINFO {
                    cbSize: std::mem::size_of::<CMINVOKECOMMANDINFO>() as u32,
                    lpVerb: PCSTR((id - 1) as usize as *const u8),
                    nShow: SW_SHOWNORMAL.0,
                    ..Default::default()
                })?;
                return Ok(Reply::Ok);
            }
            actions.push((
                key,
                String::from_utf16_lossy(&label[..n as usize]).replace('&', ""),
            ));
        }
        // Some providers expose modern IExplorerCommand directly. No raw interface leaves the STA.
        if let Ok(provider) =
            item.BindToHandler::<_, IExplorerCommandProvider>(None, &BHID_SFUIObject)
        {
            if let Ok(list) = provider.GetCommands::<_, IEnumExplorerCommand>(None) {
                let selection: IShellItemArray = SHCreateShellItemArrayFromShellItem(&item)?;
                for _ in 0..64 {
                    let mut commands = [None];
                    if list.Next(&mut commands, None).is_err() {
                        break;
                    }
                    let Some(cmd) = commands[0].take() else { break };
                    let Ok(guid) = cmd.GetCanonicalName() else {
                        continue;
                    };
                    let key = format!("modern:{guid:?}");
                    if invoke == Some(&key) {
                        cmd.Invoke(&selection, None)?;
                        return Ok(Reply::Ok);
                    }
                    if let Ok(name) = cmd.GetTitle(&selection) {
                        let title = name.to_string();
                        CoTaskMemFree(Some(name.as_ptr().cast()));
                        if let Ok(title) = title {
                            if !actions.iter().any(|(_, t)| t == &title) {
                                actions.push((key, title));
                            }
                        }
                    }
                }
            }
        }
    }
    if invoke.is_some() {
        return Err(io::Error::other("shell command no longer offered").into());
    }
    Ok(Reply::Commands(actions))
}
