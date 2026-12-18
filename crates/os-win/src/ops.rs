//! Safe RAII Win32 file mutation primitives:
//! - Chunked streaming copy (1MB reusable buffer, cooperative cancel, timestamp/attribute preservation)
//! - Extended-length `\\?\` directory creation, rename/move, permanent delete
//! - Windows Recycle Bin trash (`SHFileOperationW` with `FOF_ALLOWUNDO`, fails safely without permanent delete)
//! - Native Windows Properties sheet (`ShellExecuteExW` with verb `"properties"`)
//! - Automatic Restart Manager locking-process diagnostics on `ERROR_SHARING_VIOLATION` / `ERROR_LOCK_VIOLATION`.

use std::sync::atomic::{AtomicBool, Ordering};

use core_model::VfsPath;
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_FILE_EXISTS, ERROR_LOCK_VIOLATION,
    ERROR_SHARING_VIOLATION, FILETIME, GENERIC_READ, GENERIC_WRITE, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    CreateDirectoryW, CreateFileW, DeleteFileW, GetFileAttributesW, GetFileTime, MoveFileExW,
    ReadFile, RemoveDirectoryW, SetFileAttributesW, SetFileTime, WriteFile, CREATE_NEW,
    FILE_ATTRIBUTE_DIRECTORY, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_SEQUENTIAL_SCAN,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, INVALID_FILE_ATTRIBUTES,
    MOVEFILE_WRITE_THROUGH, OPEN_EXISTING,
};
use windows::Win32::UI::Shell::{
    SHFileOperationW, ShellExecuteExW, FOF_ALLOWUNDO, FOF_NOERRORUI, FOF_SILENT,
    FOF_WANTNUKEWARNING, FO_DELETE, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, SHFILEOPSTRUCTW,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOW;

use crate::path::{to_extended_win32_path, to_wide_null};
use crate::restart_manager::find_locking_processes;
use crate::WinOsError;

const COPY_BUF_SIZE: usize = 1024 * 1024; // 1 MiB reusable buffer

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` is an open Win32 file handle owned exclusively by this guard.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

/// Returns true if `path` currently exists on disk (supports extended `\\?\` paths).
pub fn path_exists_sync(path: &VfsPath) -> bool {
    let Some(ext) = to_extended_win32_path(path) else {
        return false;
    };
    let wide = to_wide_null(&ext);
    // SAFETY: `wide` is NUL-terminated UTF-16.
    let attrs = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
    attrs != INVALID_FILE_ATTRIBUTES
}

/// Returns true if `path` exists and is a directory.
pub fn is_dir_sync(path: &VfsPath) -> bool {
    let Some(ext) = to_extended_win32_path(path) else {
        return false;
    };
    let wide = to_wide_null(&ext);
    // SAFETY: `wide` is NUL-terminated UTF-16.
    let attrs = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
    attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0
}

/// Creates a directory at `path` using extended-length Win32 paths.
pub fn create_dir_sync(path: &VfsPath) -> Result<(), WinOsError> {
    let ext = to_extended_win32_path(path)
        .ok_or_else(|| WinOsError::InvalidPath(path.as_canonical_string()))?;
    let wide = to_wide_null(&ext);
    // SAFETY: `wide` is NUL-terminated UTF-16.
    unsafe { CreateDirectoryW(PCWSTR(wide.as_ptr()), None) }.map_err(|err| {
        let code = (err.code().0 as u32) & 0xFFFF;
        if code == ERROR_ALREADY_EXISTS.0 || code == ERROR_FILE_EXISTS.0 {
            WinOsError::Win32 {
                context: format!("directory already exists: {path}"),
                win32_code: code,
                message: err.message(),
            }
        } else {
            WinOsError::Win32 {
                context: format!("create directory {path}"),
                win32_code: err.code().0 as u32,
                message: err.message(),
            }
        }
    })
}

/// Moves a file or directory on the same volume without implicit copy/delete,
/// automatically invoking Restart Manager on sharing violations.
pub fn move_path_sync(from: &VfsPath, to: &VfsPath) -> Result<(), WinOsError> {
    let from_ext = to_extended_win32_path(from)
        .ok_or_else(|| WinOsError::InvalidPath(from.as_canonical_string()))?;
    let to_ext = to_extended_win32_path(to)
        .ok_or_else(|| WinOsError::InvalidPath(to.as_canonical_string()))?;
    let from_wide = to_wide_null(&from_ext);
    let to_wide = to_wide_null(&to_ext);

    // SAFETY: Both UTF-16 buffers are NUL-terminated for the duration of `MoveFileExW`.
    let res = unsafe {
        MoveFileExW(
            PCWSTR(from_wide.as_ptr()),
            PCWSTR(to_wide.as_ptr()),
            move_flags(),
        )
    };
    if let Err(err) = res {
        return Err(enrich_sharing_error(
            from,
            format!("move {from} -> {to}"),
            err,
        ));
    }
    Ok(())
}

/// Copies a single regular file using a 1 MiB streaming buffer, reporting written bytes via
/// `on_chunk`, checking `cancel`, and preserving NTFS timestamps & basic attributes.
///
/// Fails cleanly if `dst` already exists (`CREATE_NEW`) so overwrites can never happen silently.
pub fn copy_file_chunked_sync<F>(
    src: &VfsPath,
    dst: &VfsPath,
    cancel: &AtomicBool,
    mut on_chunk: F,
) -> Result<u64, WinOsError>
where
    F: FnMut(u64),
{
    let src_ext = to_extended_win32_path(src)
        .ok_or_else(|| WinOsError::InvalidPath(src.as_canonical_string()))?;
    let dst_ext = to_extended_win32_path(dst)
        .ok_or_else(|| WinOsError::InvalidPath(dst.as_canonical_string()))?;
    let src_wide = to_wide_null(&src_ext);
    let dst_wide = to_wide_null(&dst_ext);

    // SAFETY: Opens source read-only with sequential-scan hint.
    let src_handle = unsafe {
        CreateFileW(
            PCWSTR(src_wide.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_SEQUENTIAL_SCAN,
            None,
        )
    }
    .map_err(|err| enrich_sharing_error(src, format!("open source {src}"), err))?;
    let src_guard = OwnedHandle(src_handle);

    let mut ft_create = FILETIME::default();
    let mut ft_access = FILETIME::default();
    let mut ft_write = FILETIME::default();
    // SAFETY: `src_guard.0` is a valid open handle.
    let has_times = unsafe {
        GetFileTime(
            src_guard.0,
            Some(&mut ft_create),
            Some(&mut ft_access),
            Some(&mut ft_write),
        )
    }
    .is_ok();
    // SAFETY: `src_wide` is NUL-terminated UTF-16.
    let src_attrs = unsafe { GetFileAttributesW(PCWSTR(src_wide.as_ptr())) };

    // SAFETY: Creates destination exclusively (`CREATE_NEW`) to guarantee zero silent overwrite.
    let dst_handle = unsafe {
        CreateFileW(
            PCWSTR(dst_wide.as_ptr()),
            GENERIC_WRITE.0,
            FILE_SHARE_READ,
            None,
            CREATE_NEW,
            FILE_FLAG_SEQUENTIAL_SCAN,
            None,
        )
    }
    .map_err(|err| enrich_sharing_error(dst, format!("create destination {dst}"), err))?;
    let dst_guard = OwnedHandle(dst_handle);

    let mut buf = vec![0u8; COPY_BUF_SIZE];
    let mut total_copied: u64 = 0;

    loop {
        if cancel.load(Ordering::Relaxed) {
            // Retain the private staging name. Never unlink a possibly reused path.
            return Err(WinOsError::Cancelled);
        }

        let mut bytes_read: u32 = 0;
        // SAFETY: `buf` is valid writable slice of length `COPY_BUF_SIZE`.
        unsafe { ReadFile(src_guard.0, Some(&mut buf), Some(&mut bytes_read), None) }.map_err(
            |err| WinOsError::Win32 {
                context: format!("read {src}"),
                win32_code: err.code().0 as u32,
                message: err.message(),
            },
        )?;

        if bytes_read == 0 {
            break;
        }

        let mut written_total = 0usize;
        let to_write = bytes_read as usize;
        while written_total < to_write {
            let mut chunk_written: u32 = 0;
            // SAFETY: Slice `&buf[written_total..to_write]` is valid readable memory.
            unsafe {
                WriteFile(
                    dst_guard.0,
                    Some(&buf[written_total..to_write]),
                    Some(&mut chunk_written),
                    None,
                )
            }
            .map_err(|err| WinOsError::Win32 {
                context: format!("write {dst}"),
                win32_code: err.code().0 as u32,
                message: err.message(),
            })?;
            if chunk_written == 0 {
                return Err(WinOsError::Win32 {
                    context: format!("short write to {dst}"),
                    win32_code: 0,
                    message: "WriteFile wrote 0 bytes".to_owned(),
                });
            }
            written_total += chunk_written as usize;
        }

        total_copied = total_copied.saturating_add(u64::from(bytes_read));
        on_chunk(u64::from(bytes_read));
    }

    if has_times {
        // SAFETY: Preserves original NTFS timestamps before closing destination handle.
        let _ = unsafe {
            SetFileTime(
                dst_guard.0,
                Some(&ft_create),
                Some(&ft_access),
                Some(&ft_write),
            )
        };
    }

    drop(dst_guard);
    if src_attrs != INVALID_FILE_ATTRIBUTES {
        // SAFETY: Preserves basic file attributes on destination.
        let _ = unsafe {
            SetFileAttributesW(
                PCWSTR(dst_wide.as_ptr()),
                windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(src_attrs),
            )
        };
    }

    Ok(total_copied)
}

/// Sends a file or folder to the Windows Recycle Bin (`SHFileOperationW` + `FOF_ALLOWUNDO`).
///
/// Never silently falls back to permanent deletion if the Recycle Bin operation fails.
pub fn trash_path_sync(path: &VfsPath) -> Result<(), WinOsError> {
    // Note: `SHFileOperationW` requires double-NUL-terminated standard paths (not `\\?\`).
    let display = path.to_platform_display(true);
    let mut double_null: Vec<u16> = display.encode_utf16().collect();
    double_null.push(0);
    double_null.push(0);

    let mut op = SHFILEOPSTRUCTW {
        hwnd: windows::Win32::Foundation::HWND::default(),
        wFunc: FO_DELETE,
        pFrom: PCWSTR(double_null.as_ptr()),
        pTo: PCWSTR::null(),
        fFlags: (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOF_NOERRORUI | FOF_SILENT).0 as u16,
        fAnyOperationsAborted: windows::Win32::Foundation::BOOL(0),
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: PCWSTR::null(),
    };

    // SAFETY: `double_null` is double-NUL-terminated UTF-16 and outlives `SHFileOperationW`.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted.as_bool() {
        let processes = find_locking_processes(path).unwrap_or_default();
        if !processes.is_empty() {
            return Err(WinOsError::SharingViolation {
                win32_code: code as u32,
                processes,
            });
        }
        return Err(WinOsError::Win32 {
            context: format!("move to Recycle Bin: {path}"),
            win32_code: code as u32,
            message: format!("SHFileOperationW returned {code}"),
        });
    }
    Ok(())
}

/// Permanently deletes a single file or empty directory (supports `\\?\` extended paths).
pub fn delete_permanent_sync(path: &VfsPath) -> Result<(), WinOsError> {
    let ext = to_extended_win32_path(path)
        .ok_or_else(|| WinOsError::InvalidPath(path.as_canonical_string()))?;
    let wide = to_wide_null(&ext);

    let res = if is_dir_sync(path) {
        // SAFETY: `wide` is NUL-terminated UTF-16.
        unsafe { RemoveDirectoryW(PCWSTR(wide.as_ptr())) }
    } else {
        // SAFETY: `wide` is NUL-terminated UTF-16.
        unsafe { DeleteFileW(PCWSTR(wide.as_ptr())) }
    };

    if let Err(err) = res {
        return Err(enrich_sharing_error(
            path,
            format!("permanently delete {path}"),
            err,
        ));
    }
    Ok(())
}

/// Reads up to `max_bytes` from a file safely for MotW-safe UTF-8 text preview (zero COM handlers).
pub fn read_file_head_sync(path: &VfsPath, max_bytes: usize) -> Result<Vec<u8>, WinOsError> {
    let ext = to_extended_win32_path(path)
        .ok_or_else(|| WinOsError::InvalidPath(path.as_canonical_string()))?;
    let wide = to_wide_null(&ext);

    // SAFETY: Opens file read-only with full sharing so external editors are never blocked.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_SEQUENTIAL_SCAN,
            None,
        )
    }
    .map_err(|err| WinOsError::Win32 {
        context: format!("read preview head {path}"),
        win32_code: err.code().0 as u32,
        message: err.message(),
    })?;
    let guard = OwnedHandle(handle);

    let cap = max_bytes.min(64 * 1024);
    let mut buf = vec![0u8; cap];
    let mut read_len: u32 = 0;
    // SAFETY: `buf` is valid writable memory of length `cap`.
    unsafe { ReadFile(guard.0, Some(&mut buf), Some(&mut read_len), None) }.map_err(|err| {
        WinOsError::Win32 {
            context: format!("ReadFile preview {path}"),
            win32_code: err.code().0 as u32,
            message: err.message(),
        }
    })?;
    buf.truncate(read_len as usize);
    Ok(buf)
}

/// Opens the native Windows Properties sheet (`Alt+Enter`, `SHL-02`) for `path`.
pub fn open_properties_dialog(path: &VfsPath) -> Result<(), WinOsError> {
    let display = path.to_platform_display(true);
    let verb = HSTRING::from("properties");
    let file = HSTRING::from(display);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOW.0,
        ..Default::default()
    };
    // SAFETY: `verb` and `file` outlive `ShellExecuteExW`.
    unsafe { ShellExecuteExW(&mut info) }.map_err(|err| WinOsError::Win32 {
        context: format!("open properties for {path}"),
        win32_code: err.code().0 as u32,
        message: err.message(),
    })
}

fn enrich_sharing_error(path: &VfsPath, context: String, err: windows::core::Error) -> WinOsError {
    let code = (err.code().0 as u32) & 0xFFFF;
    if code == ERROR_SHARING_VIOLATION.0 || code == ERROR_LOCK_VIOLATION.0 {
        let processes = find_locking_processes(path).unwrap_or_default();
        return WinOsError::SharingViolation {
            win32_code: code,
            processes,
        };
    }
    WinOsError::Win32 {
        context,
        win32_code: err.code().0 as u32,
        message: err.message(),
    }
}

/// A read-only OS dialog, invoked on a worker after releasing all journal locks.
pub fn show_history(rows: &[String]) {
    use windows::{
        core::w,
        Win32::UI::WindowsAndMessaging::{MessageBoxW, IDOK, MB_OK, MB_OKCANCEL},
    };
    let mut pages = rows.chunks(4).peekable();
    loop {
        let mut body = pages
            .next()
            .map(|p| p.join("\n\n"))
            .unwrap_or_else(|| "No recorded operations".to_owned());
        let more = pages.peek().is_some();
        if more {
            body.push_str("\n\nOK for earlier entries. Cancel to close.")
        }
        let text = HSTRING::from(body);
        // SAFETY: synchronous unowned dialog. Both strings live through the call.
        let answer = unsafe {
            MessageBoxW(
                None,
                PCWSTR(text.as_ptr()),
                w!("FolioTrail · Recent history"),
                if more { MB_OKCANCEL } else { MB_OK },
            )
        };
        if !more || answer != IDOK {
            break;
        }
    }
}

fn move_flags() -> windows::Win32::Storage::FileSystem::MOVE_FILE_FLAGS {
    MOVEFILE_WRITE_THROUGH
}
#[test]
fn no_implicit_copy_delete_on_cross_volume_move() {
    assert_eq!(
        move_flags().0 & windows::Win32::Storage::FileSystem::MOVEFILE_COPY_ALLOWED.0,
        0
    );
}

/// Worker-thread prompt. No parent HWND means the other pane can keep working.
pub fn conflict_choice(dest: &VfsPath) -> Option<bool> {
    use windows::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, IDNO, IDYES, MB_ICONQUESTION, MB_YESNOCANCEL,
    };
    let text=to_wide_null(&format!("Name conflicts in {}\n\nYes: keep both versions\nNo: skip existing names\nCancel: stop before writing\n\nApplies to this batch. No overwrites.",dest));
    // SAFETY: null owner, both NUL-terminated inputs outlive the modal call.
    let answer = unsafe {
        MessageBoxW(
            None,
            PCWSTR(text.as_ptr()),
            windows::core::w!("FolioTrail"),
            MB_YESNOCANCEL | MB_ICONQUESTION,
        )
    };
    match answer {
        IDYES => Some(true),
        IDNO => Some(false),
        _ => None,
    }
}
