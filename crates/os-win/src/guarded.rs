use core_model::FileId;
use std::{
    fs::OpenOptions,
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
};
use windows::Win32::{
    Foundation::{BOOLEAN, HANDLE},
    Storage::FileSystem::{
        FileDispositionInfo, GetFileInformationByHandle, SetFileInformationByHandle,
        BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_DISPOSITION_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
        FILE_READ_ATTRIBUTES, FILE_SHARE_READ,
    },
};

/// The directory handle denies replacement and opens the reparse point itself.
/// The kernel tests emptiness at disposition time; there is no recursive fallback.
pub fn remove_owned_empty(path: &Path, expected: FileId) -> io::Result<()> {
    let file = OpenOptions::new()
        .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)?;
    let handle = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns this live handle throughout, info is initialized writable storage.
    unsafe { GetFileInformationByHandle(handle, &mut info) }?;
    let id = FileId::new(
        info.dwVolumeSerialNumber.into(),
        (u128::from(info.nFileIndexHigh) << 32) | u128::from(info.nFileIndexLow),
    );
    if id != expected
        || id.object_id == 0
        || info.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_REPARSE_POINT.0)
            != FILE_ATTRIBUTE_DIRECTORY.0
    {
        return Err(io::Error::other("directory identity changed"));
    }
    let disposition = FILE_DISPOSITION_INFO {
        DeleteFile: BOOLEAN(1),
    };
    // SAFETY: the verified handle remains open; pointer, size and class describe one FILE_DISPOSITION_INFO.
    unsafe {
        SetFileInformationByHandle(
            handle,
            FileDispositionInfo,
            std::ptr::from_ref(&disposition).cast(),
            std::mem::size_of_val(&disposition) as u32,
        )
    }?;
    Ok(())
}

/// Atomic, same-volume quarantine/restore. Bind the rename to the checked object,
/// denying concurrent writers and name swaps for the lifetime of the operation.
pub fn rename_owned(from: &Path, to: &Path, expected: FileId) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{FileRenameInfo, FILE_RENAME_INFO};
    let file = OpenOptions::new()
        .access_mode(DELETE.0 | FILE_READ_ATTRIBUTES.0)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(from)?;
    let handle = HANDLE(file.as_raw_handle());
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the RAII file owns the handle, and info is a valid writable structure.
    unsafe { GetFileInformationByHandle(handle, &mut info) }?;
    let id = FileId::new(
        info.dwVolumeSerialNumber.into(),
        (u128::from(info.nFileIndexHigh) << 32) | u128::from(info.nFileIndexLow),
    );
    if id != expected
        || id.object_id == 0
        || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0 && info.nNumberOfLinks != 1)
    {
        return Err(io::Error::other("identity changed or linked file"));
    }
    let wide: Vec<_> = to.as_os_str().encode_wide().collect();
    if wide.len() > 32767 || wide.contains(&0) || !to.is_absolute() {
        return Err(io::Error::other("invalid destination"));
    }
    let bytes = std::mem::size_of::<FILE_RENAME_INFO>() + wide.len() * 2;
    let mut storage = vec![0u64; bytes.div_ceil(8)];
    let header = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: zeroed u64 allocation provides the alignment and capacity for the
    // header plus the entire UTF-16 suffix; the default flags forbid replacement.
    unsafe {
        (*header).FileNameLength = (wide.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            wide.as_ptr(),
            std::ptr::addr_of_mut!((*header).FileName).cast::<u16>(),
            wide.len(),
        );
        SetFileInformationByHandle(handle, FileRenameInfo, header.cast(), bytes as u32)?;
    }
    Ok(())
}

/// Read the NTFS change number for a selected file, never a volume-wide scan.
/// Unsupported providers and unfamiliar record formats force a full rehash.
pub fn file_usn(path: &Path) -> Option<i64> {
    use windows::Win32::System::{Ioctl::FSCTL_READ_FILE_USN_DATA, IO::DeviceIoControl};
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(path)
        .ok()?;
    let mut buf = [0u8; 4096];
    let mut used = 0;
    // SAFETY: synchronous call on a live file, no input or OVERLAPPED,
    // output buffer and byte count are valid until completion.
    unsafe {
        DeviceIoControl(
            HANDLE(file.as_raw_handle()),
            FSCTL_READ_FILE_USN_DATA,
            None,
            0,
            Some(buf.as_mut_ptr().cast()),
            buf.len() as u32,
            Some(&mut used),
            None,
        )
    }
    .ok()?;
    if used < 60 || u16::from_le_bytes([buf[4], buf[5]]) != 2 {
        return None;
    }
    let value = i64::from_le_bytes(buf[24..32].try_into().ok()?);
    (value > 0).then_some(value)
}
