//! A single user-approved mkdir, no privileged command server or writable request file.
use std::{
    fs::OpenOptions,
    io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    os::windows::io::{FromRawHandle, OwnedHandle},
    path::Path,
};
use windows::{
    core::{w, HSTRING, PCWSTR},
    Win32::{
        Foundation::WAIT_OBJECT_0,
        Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ, FILE_SHARE_WRITE,
        },
        System::Threading::{GetExitCodeProcess, WaitForSingleObject},
        UI::{
            Shell::{IsUserAnAdmin, ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW},
            WindowsAndMessaging::{MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO},
        },
    },
};

fn valid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() > 3
        && b.len() < 1024
        && b[0].is_ascii_alphabetic()
        && &b[1..3] == b":\\"
        && s[3..].split('\\').all(|part| {
            !part.is_empty()
                && !part.ends_with(['.', ' '])
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || " ._()-".contains(c))
        })
}
fn confirm(text: &str) -> bool {
    let msg = HSTRING::from(text);
    // SAFETY: no owner, synchronous call, both UTF-16 strings remain valid.
    unsafe {
        MessageBoxW(
            None,
            PCWSTR(msg.as_ptr()),
            w!("FolioTrail"),
            MB_YESNO | MB_DEFBUTTON2 | MB_ICONWARNING,
        ) == IDYES
    }
}
fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "Elevation cancelled or target refused",
    )
}

pub fn request(parent: &str) -> io::Result<()> {
    if !valid(parent) || !confirm(&format!("Request administrator permission to create {parent}\\New Folder?\nThis action has no automatic undo.")){return Err(denied())}
    let worker = std::env::current_exe()?.with_file_name("elev-worker-win.exe");
    let file = HSTRING::from(worker.as_os_str());
    let params = HSTRING::from(format!("--mkdir \"{parent}\""));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: 1,
        ..Default::default()
    };
    // SAFETY: UAC uses the absolute sibling executable, all strings are live. The process
    // handle returned under NOCLOSEPROCESS transfers ownership once to OwnedHandle.
    unsafe {
        ShellExecuteExW(&mut info)?;
        if info.hProcess.is_invalid() {
            return Err(denied());
        }
        let _process = OwnedHandle::from_raw_handle(info.hProcess.0);
        let mut code = 1;
        if WaitForSingleObject(info.hProcess, 120000) != WAIT_OBJECT_0 {
            return Err(io::Error::other(
                "Elevation status unknown. Refresh the folder.",
            ));
        }
        GetExitCodeProcess(info.hProcess, &mut code)?;
        if code != 0 {
            return Err(denied());
        }
    }
    Ok(())
}
pub fn create_confirmed(parent: &str) -> io::Result<()> {
    // SAFETY: token query takes no pointers and retains no state.
    if !valid(parent) || !unsafe { IsUserAnAdmin() }.as_bool() {
        return Err(denied());
    }
    let dir = Path::new(parent);
    let mut pins = Vec::new();
    for p in dir.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let file = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0 | FILE_FLAG_BACKUP_SEMANTICS.0)
            .open(p)?;
        let meta = file.metadata()?;
        if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
            return Err(denied());
        }
        pins.push(file);
    }
    let real = dir.canonicalize()?;
    if real.to_str() != Some(&format!(r"\\?\{parent}"))
        || !confirm(&format!(
            "As administrator, create only this empty directory?\n{parent}\\New Folder"
        ))
    {
        return Err(denied());
    }
    std::fs::create_dir(real.join("New Folder"))
}
#[test]
fn narrow_protocol() {
    assert!(valid(r"C:\Test Folder\中文"));
    for p in [
        r"\\host\folder",
        r"C:\..\system",
        r"C:\a:b",
        r"C:\a\",
        r"relative",
        "C:\\a\" --delete",
        r"\\?\C:\a",
    ] {
        assert!(!valid(p))
    }
}
