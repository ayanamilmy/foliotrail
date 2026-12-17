//! Overflow-resilient `ReadDirectoryChangesW` directory watcher (`AGENTS.md` §4.4).
//!
//! Runs on a dedicated blocking thread per watched directory, emits raw change records into a
//! channel, and handles `ERROR_NOTIFY_ENUM_DIR` / zero-byte overflow by emitting an explicit
//! `Overflow` event rather than silently dropping updates.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use core_model::VfsPath;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_NOTIFY_ENUM_DIR, ERROR_OPERATION_ABORTED, HANDLE,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadDirectoryChangesW, FILE_ACTION_ADDED, FILE_ACTION_MODIFIED,
    FILE_ACTION_REMOVED, FILE_ACTION_RENAMED_NEW_NAME, FILE_ACTION_RENAMED_OLD_NAME,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_DIR_NAME,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
    FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::CancelIoEx;

use crate::path::{to_extended_win32_path, to_wide_null};
use crate::WinOsError;

const WATCH_BUF_BYTES: usize = 64 * 1024;

/// Raw filesystem notification emitted by `ReadDirectoryChangesW`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WinWatchEvent {
    Created(VfsPath),
    Modified(VfsPath),
    Deleted(VfsPath),
    Renamed { from: VfsPath, to: VfsPath },
    Overflow(VfsPath),
}

/// Handle to a running Win32 directory watcher; stops and cleans up deterministically on drop.
pub struct WinDirWatcher {
    stop_flag: Arc<AtomicBool>,
    dir_handle_raw: isize,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for WinDirWatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WinDirWatcher").finish_non_exhaustive()
    }
}

impl Drop for WinDirWatcher {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if self.dir_handle_raw != 0 {
            let h = HANDLE(self.dir_handle_raw as *mut std::ffi::c_void);
            // SAFETY: `CancelIoEx` safely unblocks the synchronous `ReadDirectoryChangesW` call.
            let _ = unsafe { CancelIoEx(h, None) };
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
        if self.dir_handle_raw != 0 {
            let h = HANDLE(self.dir_handle_raw as *mut std::ffi::c_void);
            // SAFETY: Worker thread has joined; closing the directory handle now cannot race.
            let _ = unsafe { CloseHandle(h) };
            self.dir_handle_raw = 0;
        }
    }
}

/// Starts watching `dir` (non-recursive) via `ReadDirectoryChangesW` and invokes `on_event` on
/// each notification or overflow.
pub fn start_directory_watcher<F>(
    dir: &VfsPath,
    mut on_event: F,
) -> Result<WinDirWatcher, WinOsError>
where
    F: FnMut(WinWatchEvent) + Send + 'static,
{
    let ext = to_extended_win32_path(dir)
        .ok_or_else(|| WinOsError::InvalidPath(dir.as_canonical_string()))?;
    let wide = to_wide_null(&ext);

    // SAFETY: Opens directory handle with `FILE_LIST_DIRECTORY` and full sharing.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }
    .map_err(|err| WinOsError::Win32 {
        context: format!("open watcher handle for {dir}"),
        win32_code: err.code().0 as u32,
        message: err.message(),
    })?;

    let handle_raw = handle.0 as isize;
    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_for_thread = Arc::clone(&stop_flag);
    let watched_dir = dir.clone();

    let thread = std::thread::Builder::new()
        .name("foliotrail-watch".to_owned())
        .spawn(move || {
            let h = HANDLE(handle_raw as *mut std::ffi::c_void);
            // 4-byte aligned buffer for `FILE_NOTIFY_INFORMATION`.
            let mut buffer = vec![0u32; WATCH_BUF_BYTES / 4];
            let filter = FILE_NOTIFY_CHANGE_FILE_NAME
                | FILE_NOTIFY_CHANGE_DIR_NAME
                | FILE_NOTIFY_CHANGE_SIZE
                | FILE_NOTIFY_CHANGE_LAST_WRITE;

            while !stop_for_thread.load(Ordering::Relaxed) {
                let mut bytes_returned: u32 = 0;
                // SAFETY: `buffer` is 4-byte aligned with exact byte length `WATCH_BUF_BYTES`.
                let res = unsafe {
                    ReadDirectoryChangesW(
                        h,
                        buffer.as_mut_ptr().cast(),
                        WATCH_BUF_BYTES as u32,
                        false,
                        filter,
                        Some(&mut bytes_returned),
                        None,
                        None,
                    )
                };

                if stop_for_thread.load(Ordering::Relaxed) {
                    break;
                }

                match res {
                    Ok(()) => {
                        if bytes_returned == 0 {
                            on_event(WinWatchEvent::Overflow(watched_dir.clone()));
                            continue;
                        }
                        parse_notify_records(
                            &buffer,
                            bytes_returned as usize,
                            &watched_dir,
                            &mut on_event,
                        );
                    }
                    Err(err) => {
                        let code = (err.code().0 as u32) & 0xFFFF;
                        if code == ERROR_OPERATION_ABORTED.0 {
                            break;
                        }
                        if code == ERROR_NOTIFY_ENUM_DIR.0 {
                            on_event(WinWatchEvent::Overflow(watched_dir.clone()));
                            continue;
                        }
                        // Unknown transient error: request diff refresh and exit cleanly.
                        on_event(WinWatchEvent::Overflow(watched_dir.clone()));
                        break;
                    }
                }
            }
        })
        .map_err(|err| WinOsError::Win32 {
            context: "spawn watcher thread".to_owned(),
            win32_code: 0,
            message: err.to_string(),
        })?;

    Ok(WinDirWatcher {
        stop_flag,
        dir_handle_raw: handle_raw,
        thread: Some(thread),
    })
}

fn parse_notify_records<F>(buffer: &[u32], byte_len: usize, dir: &VfsPath, on_event: &mut F)
where
    F: FnMut(WinWatchEvent),
{
    let base = buffer.as_ptr().cast::<u8>();
    let mut offset = 0usize;
    let mut pending_rename_old: Option<VfsPath> = None;

    while offset + std::mem::size_of::<FILE_NOTIFY_INFORMATION>() <= byte_len {
        // SAFETY: `offset` is bounded by `byte_len` and aligned to 4 bytes by Win32 contract.
        let info = unsafe { &*(base.add(offset).cast::<FILE_NOTIFY_INFORMATION>()) };
        let name_bytes = info.FileNameLength as usize;
        let name_units = name_bytes / 2;
        let name_ptr = std::ptr::addr_of!(info.FileName).cast::<u16>();

        let name = if offset + 12 + name_bytes <= byte_len {
            // SAFETY: Bounds checked against `byte_len` above.
            let slice = unsafe { std::slice::from_raw_parts(name_ptr, name_units) };
            String::from_utf16_lossy(slice)
        } else {
            break;
        };

        let full_path = dir.join(&name);
        match info.Action {
            FILE_ACTION_ADDED => on_event(WinWatchEvent::Created(full_path)),
            FILE_ACTION_REMOVED => on_event(WinWatchEvent::Deleted(full_path)),
            FILE_ACTION_MODIFIED => on_event(WinWatchEvent::Modified(full_path)),
            FILE_ACTION_RENAMED_OLD_NAME => {
                pending_rename_old = Some(full_path);
            }
            FILE_ACTION_RENAMED_NEW_NAME => {
                if let Some(from) = pending_rename_old.take() {
                    on_event(WinWatchEvent::Renamed {
                        from,
                        to: full_path,
                    });
                } else {
                    on_event(WinWatchEvent::Created(full_path));
                }
            }
            _ => {}
        }

        if info.NextEntryOffset == 0 {
            break;
        }
        offset = offset.saturating_add(info.NextEntryOffset as usize);
    }
}
