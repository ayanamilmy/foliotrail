//! Safe RAII wrappers for Win32 directory enumeration, natural collation, FileId queries, and file operations.

use std::cmp::Ordering;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};

use core_model::{
    CloudStatus, DirectorySnapshot, DirectorySnapshotBuilder, EntryFlags, EntryKind, FileId,
    SnapshotEntryInput, VfsPath,
};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_LOCK_VIOLATION, ERROR_NO_MORE_FILES, ERROR_SHARING_VIOLATION,
    FILETIME, HANDLE, INVALID_HANDLE_VALUE, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW,
    FindNextFileW, GetDiskFreeSpaceExW, GetDriveTypeW, GetFileInformationByHandle,
    GetLogicalDrives, GetVolumeInformationW, MoveFileExW, BY_HANDLE_FILE_INFORMATION,
    FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_PINNED, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE, FILE_ATTRIBUTE_SYSTEM,
    FILE_ATTRIBUTE_UNPINNED, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FIND_FIRST_EX_LARGE_FETCH,
    MOVEFILE_WRITE_THROUGH, OPEN_EXISTING, WIN32_FIND_DATAW,
};
use windows::Win32::System::SystemServices::{IO_REPARSE_TAG_MOUNT_POINT, IO_REPARSE_TAG_SYMLINK};
use windows::Win32::UI::Shell::{ShellExecuteW, StrCmpLogicalW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::path::{to_extended_win32_path, to_wide_null};
use crate::restart_manager::find_locking_processes;
use crate::WinOsError;

/// Windows FILETIME epoch offset to UNIX epoch in 100-nanosecond ticks.
const WINDOWS_TO_UNIX_TICKS: i64 = 116_444_736_000_000_000;

/// RAII wrapper for a `FindFirstFileExW` search handle.
struct FindHandle(HANDLE);

impl Drop for FindHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was returned by `FindFirstFileExW` and is still open.
            let _ = unsafe { FindClose(self.0) };
        }
    }
}

/// RAII wrapper for a Win32 `HANDLE` created via `CreateFileW`.
struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: `self.0` was opened by `CreateFileW` and has not been closed yet.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

/// Compares two filenames using Windows `StrCmpLogicalW` (natural numeric + localized/Pinyin collation).
///
/// Uses a stack UTF-16 buffer for typical filenames (<128 UTF-16 code units) to avoid heap allocations.
pub fn compare_names_natural(a: &str, b: &str) -> Ordering {
    const STACK_CAP: usize = 128;

    let mut stack_a = [0u16; STACK_CAP];
    let mut stack_b = [0u16; STACK_CAP];

    let mut heap_a = Vec::new();
    let mut heap_b = Vec::new();

    let ptr_a = encode_wide_stack_or_heap(a, &mut stack_a, &mut heap_a);
    let ptr_b = encode_wide_stack_or_heap(b, &mut stack_b, &mut heap_b);

    // SAFETY: Both pointers reference valid NUL-terminated UTF-16 buffers that outlive the call.
    let cmp = unsafe { StrCmpLogicalW(PCWSTR(ptr_a), PCWSTR(ptr_b)) };
    cmp.cmp(&0)
}

fn encode_wide_stack_or_heap(s: &str, stack: &mut [u16; 128], heap: &mut Vec<u16>) -> *const u16 {
    let mut len = 0usize;
    let mut overflow = false;
    for unit in s.encode_utf16() {
        if len + 1 >= stack.len() {
            overflow = true;
            break;
        }
        stack[len] = unit;
        len += 1;
    }
    if !overflow {
        stack[len] = 0;
        stack.as_ptr()
    } else {
        heap.clear();
        heap.extend(s.encode_utf16());
        heap.push(0);
        heap.as_ptr()
    }
}

/// Detailed metadata for a mounted Windows logical drive (for Sidebar capacity bars).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveInfo {
    pub path: VfsPath,
    pub label: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub is_removable: bool,
    pub is_network: bool,
}

const DRIVE_REMOVABLE_TYPE: u32 = 2;
const DRIVE_REMOTE_TYPE: u32 = 4;

/// Enumerates mounted Windows logical drives with volume labels and storage capacity.
pub fn enumerate_drives_detailed_sync() -> Vec<DriveInfo> {
    // SAFETY: `GetLogicalDrives` has no preconditions.
    let mask = unsafe { GetLogicalDrives() };
    let mut drives = Vec::new();

    for bit in 0u8..26 {
        if (mask & (1u32 << bit)) == 0 {
            continue;
        }
        let letter = (b'A' + bit) as char;
        let root = format!("{letter}:\\");
        let wide_root = to_wide_null(&root);

        // SAFETY: `wide_root` is valid NUL-terminated UTF-16.
        let drive_type = unsafe { GetDriveTypeW(PCWSTR(wide_root.as_ptr())) };
        let is_removable = drive_type == DRIVE_REMOVABLE_TYPE;
        let is_network = drive_type == DRIVE_REMOTE_TYPE;

        let mut vol_name = [0u16; 128];
        // SAFETY: `vol_name` is valid writable UTF-16 buffer.
        let name_ok = unsafe {
            GetVolumeInformationW(
                PCWSTR(wide_root.as_ptr()),
                Some(&mut vol_name),
                None,
                None,
                None,
                None,
            )
        }
        .is_ok();
        let raw_label = if name_ok {
            let len = vol_name
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(vol_name.len());
            String::from_utf16_lossy(&vol_name[..len])
        } else {
            String::new()
        };
        let label = if raw_label.is_empty() {
            format!("Local Disk ({letter}:)")
        } else {
            format!("{raw_label} ({letter}:)")
        };

        let (free_bytes, total_bytes) = query_disk_space_wide(&wide_root).unwrap_or((0, 0));

        drives.push(DriveInfo {
            path: VfsPath::from_raw(&root),
            label,
            total_bytes,
            free_bytes,
            is_removable,
            is_network,
        });
    }

    drives
}

/// Queries `(free_bytes, total_bytes)` for the volume containing `path`.
pub fn query_volume_space_sync(path: &VfsPath) -> Option<(u64, u64)> {
    let extended = to_extended_win32_path(path)?;
    let wide = to_wide_null(&extended);
    query_disk_space_wide(&wide)
}

fn query_disk_space_wide(wide_path: &[u16]) -> Option<(u64, u64)> {
    let mut free_avail: u64 = 0;
    let mut total: u64 = 0;
    let mut total_free: u64 = 0;
    // SAFETY: `wide_path` is NUL-terminated UTF-16 and output pointers are valid stack locals.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide_path.as_ptr()),
            Some(&mut free_avail),
            Some(&mut total),
            Some(&mut total_free),
        )
    }
    .is_ok();
    if ok {
        Some((free_avail, total))
    } else {
        None
    }
}

/// Launches a terminal (`cmd`, `wt`, `pwsh`, `powershell`) in `cwd` via `ShellExecuteW`.
pub fn launch_terminal_in_dir(shell: &str, cwd: &VfsPath) -> Result<(), WinOsError> {
    let dir_str = cwd.to_platform_display(true);
    let verb = HSTRING::from("open");
    let exe = HSTRING::from(shell);
    let dir = HSTRING::from(dir_str);

    // SAFETY: `verb`, `exe`, and `dir` are valid NUL-terminated `HSTRING`s.
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(exe.as_ptr()),
            PCWSTR::null(),
            PCWSTR(dir.as_ptr()),
            SW_SHOWNORMAL,
        )
    };
    let code = res.0 as isize;
    if code <= 32 {
        return Err(WinOsError::Win32 {
            context: format!("launch terminal `{shell}` in {cwd}"),
            win32_code: code.max(0) as u32,
            message: format!("ShellExecuteW returned {code}"),
        });
    }
    Ok(())
}

/// Enumerates mounted Windows drive letters as a virtual `DirectorySnapshot`.
pub fn enumerate_volumes_sync() -> DirectorySnapshot {
    // SAFETY: `GetLogicalDrives` has no preconditions and returns a drive bitmask.
    let mask = unsafe { GetLogicalDrives() };
    let mut builder = DirectorySnapshotBuilder::with_capacity(VfsPath::volumes_root(), 8);

    for bit in 0u8..26 {
        if (mask & (1u32 << bit)) != 0 {
            let letter = (b'A' + bit) as char;
            let drive = format!("{letter}:\\");
            builder.push(SnapshotEntryInput {
                name: &drive,
                file_id: FileId::new(u64::from(bit) + 1, 0),
                kind: EntryKind::Volume,
                size: 0,
                modified_ns: 0,
                created_ns: 0,
                flags: EntryFlags::empty(),
                cloud_status: CloudStatus::Local,
            });
        }
    }

    builder.build()
}

/// Enumerates a directory using `FindFirstFileExW` (`FindExInfoBasic` + `FIND_FIRST_EX_LARGE_FETCH`).
///
/// Strictly read-only: reads attributes, reparse tags, and CfApi cloud status flags from directory
/// records WITHOUT opening files, triggering cloud hydration, or mutating `LastAccessTime`.
pub fn enumerate_directory_sync(
    path: &VfsPath,
    cancel: &AtomicBool,
) -> Result<DirectorySnapshot, WinOsError> {
    if path.is_virtual() {
        return Ok(enumerate_volumes_sync());
    }

    let extended = to_extended_win32_path(path)
        .ok_or_else(|| WinOsError::InvalidPath(path.as_canonical_string()))?;

    let mut pattern = extended;
    if !pattern.ends_with('\\') {
        pattern.push('\\');
    }
    pattern.push('*');

    let wide_pattern = to_wide_null(&pattern);
    let mut find_data = WIN32_FIND_DATAW::default();

    // SAFETY: `wide_pattern` is NUL-terminated UTF-16 and `find_data` is valid writable memory.
    let handle_res = unsafe {
        FindFirstFileExW(
            PCWSTR(wide_pattern.as_ptr()),
            FindExInfoBasic,
            std::ptr::from_mut(&mut find_data).cast(),
            FindExSearchNameMatch,
            None,
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };

    let handle = match handle_res {
        Ok(h) if h != INVALID_HANDLE_VALUE => FindHandle(h),
        Ok(_) => {
            return Err(win32_err(
                format!("FindFirstFileExW returned invalid handle for {path}"),
                unsafe { GetLastError() },
            ));
        }
        Err(err) => {
            let code = err.code().0 as u32 & 0xFFFF;
            if code == ERROR_NO_MORE_FILES.0 {
                return Ok(DirectorySnapshot::empty(path.clone()));
            }
            return Err(WinOsError::Win32 {
                context: format!("enumerate directory {path}"),
                win32_code: err.code().0 as u32,
                message: err.message(),
            });
        }
    };

    let mut builder = DirectorySnapshotBuilder::with_capacity(path.clone(), 256);
    let mut name_buf = String::with_capacity(128);
    let mut counter: u32 = 0;

    loop {
        if (counter & 0x3FF) == 0 && cancel.load(AtomicOrdering::Relaxed) {
            return Err(WinOsError::Cancelled);
        }
        counter = counter.wrapping_add(1);

        decode_find_name(&find_data.cFileName, &mut name_buf);
        if name_buf != "." && name_buf != ".." {
            let attrs = find_data.dwFileAttributes;
            let (kind, flags, cloud_status) = classify_attributes(attrs, find_data.dwReserved0);
            let size =
                (u64::from(find_data.nFileSizeHigh) << 32) | u64::from(find_data.nFileSizeLow);
            let modified_ns = filetime_to_unix_ns(find_data.ftLastWriteTime);
            let created_ns = filetime_to_unix_ns(find_data.ftCreationTime);

            builder.push(SnapshotEntryInput {
                name: &name_buf,
                file_id: FileId::INVALID,
                kind,
                size,
                modified_ns,
                created_ns,
                flags,
                cloud_status,
            });
        }

        // SAFETY: `handle.0` is an open find handle and `find_data` is valid writable memory.
        let next = unsafe { FindNextFileW(handle.0, &mut find_data) };
        if let Err(err) = next {
            let raw_win32 = (err.code().0 as u32) & 0xFFFF;
            if raw_win32 == ERROR_NO_MORE_FILES.0 {
                break;
            }
            return Err(WinOsError::Win32 {
                context: format!("FindNextFileW in {path}"),
                win32_code: err.code().0 as u32,
                message: err.message(),
            });
        }
    }

    Ok(builder.build())
}

/// Queries the persistent `(VolumeSerialNumber, FileIndex)` identifier without opening file data
/// or hydrating cloud placeholders.
pub fn query_file_id_sync(path: &VfsPath) -> Result<FileId, WinOsError> {
    let extended = to_extended_win32_path(path)
        .ok_or_else(|| WinOsError::InvalidPath(path.as_canonical_string()))?;
    let wide = to_wide_null(&extended);

    // SAFETY: `wide` is NUL-terminated UTF-16; desired access `0` performs metadata-only open
    // without triggering cloud hydration or mutating `LastAccessTime`.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }
    .map_err(|err| WinOsError::Win32 {
        context: format!("open metadata handle for {path}"),
        win32_code: err.code().0 as u32,
        message: err.message(),
    })?;

    let guard = OwnedHandle(handle);
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `guard.0` is a valid open handle and `info` is valid writable memory.
    unsafe { GetFileInformationByHandle(guard.0, &mut info) }.map_err(|err| WinOsError::Win32 {
        context: format!("GetFileInformationByHandle for {path}"),
        win32_code: err.code().0 as u32,
        message: err.message(),
    })?;

    let index = (u128::from(info.nFileIndexHigh) << 32) | u128::from(info.nFileIndexLow);
    Ok(FileId::new(u64::from(info.dwVolumeSerialNumber), index))
}

/// Stable identity for a native local path (volume serial + NTFS file index), opened metadata-only
/// with reparse-point semantics so cloud placeholders are never hydrated.
pub fn query_path_file_identity_sync(path: &std::path::Path) -> Option<String> {
    let raw = path.to_string_lossy();
    let vfs = VfsPath::from_raw(&raw);
    let id = query_file_id_sync(&vfs).ok()?;
    id.is_valid()
        .then(|| format!("{}:{}", id.volume, id.object_id))
}

/// Available bytes for a local native path (free to the calling user, same as Explorer's value).
pub fn query_path_free_space_sync(path: &std::path::Path) -> Option<u64> {
    let raw = path.to_string_lossy();
    let vfs = VfsPath::from_raw(&raw);
    query_volume_space_sync(&vfs).map(|(free, _)| free)
}

/// Renames a path using extended-length Win32 paths.
///
/// On `ERROR_SHARING_VIOLATION` or `ERROR_LOCK_VIOLATION`, automatically invokes the Windows
/// Restart Manager API to identify locking processes.
pub fn rename_path_sync(from: &VfsPath, to: &VfsPath) -> Result<(), WinOsError> {
    let from_ext = to_extended_win32_path(from)
        .ok_or_else(|| WinOsError::InvalidPath(from.as_canonical_string()))?;
    let to_ext = to_extended_win32_path(to)
        .ok_or_else(|| WinOsError::InvalidPath(to.as_canonical_string()))?;

    let from_wide = to_wide_null(&from_ext);
    let to_wide = to_wide_null(&to_ext);

    // SAFETY: Both UTF-16 buffers are NUL-terminated and live for the duration of the call.
    let result = unsafe {
        MoveFileExW(
            PCWSTR(from_wide.as_ptr()),
            PCWSTR(to_wide.as_ptr()),
            MOVEFILE_WRITE_THROUGH,
        )
    };

    if let Err(err) = result {
        let code = (err.code().0 as u32) & 0xFFFF;
        if code == ERROR_SHARING_VIOLATION.0 || code == ERROR_LOCK_VIOLATION.0 {
            let processes = find_locking_processes(from).unwrap_or_default();
            return Err(WinOsError::SharingViolation {
                win32_code: code,
                processes,
            });
        }
        return Err(WinOsError::Win32 {
            context: format!("rename {from} -> {to}"),
            win32_code: err.code().0 as u32,
            message: err.message(),
        });
    }

    Ok(())
}

/// Opens a file with its registered Windows default handler via `ShellExecuteW`.
pub fn shell_open_path(path: &VfsPath) -> Result<(), WinOsError> {
    let display = path.to_platform_display(true);
    let target = HSTRING::from(display);
    let verb = HSTRING::from("open");

    // SAFETY: `verb` and `target` are valid NUL-terminated `HSTRING`s; `ShellExecuteW` returns an
    // `HINSTANCE` whose integer value > 32 indicates success.
    let res = unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(target.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    let code = res.0 as isize;
    if code <= 32 {
        return Err(WinOsError::Win32 {
            context: format!("ShellExecuteW open {path}"),
            win32_code: code.max(0) as u32,
            message: format!("ShellExecuteW failed with code {code}"),
        });
    }
    Ok(())
}

fn decode_find_name(raw: &[u16], out: &mut String) {
    out.clear();
    let len = raw.iter().position(|&c| c == 0).unwrap_or(raw.len());
    for ch in std::char::decode_utf16(raw[..len].iter().copied()) {
        out.push(ch.unwrap_or('\u{FFFD}'));
    }
}

fn classify_attributes(attrs: u32, reparse_tag: u32) -> (EntryKind, EntryFlags, CloudStatus) {
    let mut flags = EntryFlags::empty();
    if (attrs & FILE_ATTRIBUTE_HIDDEN.0) != 0 {
        flags |= EntryFlags::HIDDEN;
    }
    if (attrs & FILE_ATTRIBUTE_SYSTEM.0) != 0 {
        flags |= EntryFlags::SYSTEM;
    }
    if (attrs & FILE_ATTRIBUTE_READONLY.0) != 0 {
        flags |= EntryFlags::READ_ONLY;
    }
    if (attrs & FILE_ATTRIBUTE_ARCHIVE.0) != 0 {
        flags |= EntryFlags::ARCHIVE;
    }
    if (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
        flags |= EntryFlags::REPARSE_POINT;
    }
    if (attrs & FILE_ATTRIBUTE_SPARSE_FILE.0) != 0 {
        flags |= EntryFlags::SPARSE;
    }
    if (attrs & FILE_ATTRIBUTE_COMPRESSED.0) != 0 {
        flags |= EntryFlags::COMPRESSED;
    }

    let kind = if (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
        match reparse_tag {
            IO_REPARSE_TAG_SYMLINK => EntryKind::Symlink,
            IO_REPARSE_TAG_MOUNT_POINT => EntryKind::Junction,
            _ if (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0 => EntryKind::Directory,
            _ => EntryKind::File,
        }
    } else if (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
        EntryKind::Directory
    } else {
        EntryKind::File
    };

    let cloud_status = if (attrs & FILE_ATTRIBUTE_PINNED.0) != 0 {
        CloudStatus::Pinned
    } else if (attrs & FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0) != 0
        || (attrs & FILE_ATTRIBUTE_RECALL_ON_OPEN.0) != 0
        || (attrs & FILE_ATTRIBUTE_OFFLINE.0) != 0
    {
        CloudStatus::Dehydrated
    } else if (attrs & FILE_ATTRIBUTE_UNPINNED.0) != 0 {
        CloudStatus::Hydrated
    } else {
        CloudStatus::Local
    };

    (kind, flags, cloud_status)
}

fn filetime_to_unix_ns(ft: FILETIME) -> i64 {
    let ticks = ((u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)) as i64;
    if ticks <= WINDOWS_TO_UNIX_TICKS {
        return 0;
    }
    (ticks - WINDOWS_TO_UNIX_TICKS).saturating_mul(100)
}

fn win32_err(context: String, code: WIN32_ERROR) -> WinOsError {
    WinOsError::Win32 {
        context,
        win32_code: code.0,
        message: format!("WIN32_ERROR({})", code.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_natural_collation_orders_digits_and_cjk_safely() {
        assert_eq!(
            compare_names_natural("file2.txt", "file10.txt"),
            Ordering::Less
        );
        assert_eq!(compare_names_natural("a.txt", "a.txt"), Ordering::Equal);
        // Very long filename exercises heap fallback path without panicking.
        let long_a = format!("{}_2.txt", "x".repeat(200));
        let long_b = format!("{}_10.txt", "x".repeat(200));
        assert_eq!(compare_names_natural(&long_a, &long_b), Ordering::Less);
    }

    #[test]
    fn volumes_enumeration_finds_at_least_one_drive() {
        let snap = enumerate_volumes_sync();
        assert!(!snap.is_empty());
    }
}
