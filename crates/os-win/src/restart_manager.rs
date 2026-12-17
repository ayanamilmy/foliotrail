//! Safe RAII wrapper around the Windows Restart Manager API (`RmStartSession` / `RmGetList`)
//! for identifying processes locking a file during sharing violations.

use core_model::VfsPath;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
use windows::Win32::System::RestartManager::{
    RmEndSession, RmGetList, RmRegisterResources, RmStartSession, CCH_RM_SESSION_KEY,
    RM_PROCESS_INFO,
};

use crate::path::to_wide_null;
use crate::{LockingProcessInfo, WinOsError};

/// RAII Restart Manager session guard.
struct RmSession {
    handle: u32,
}

impl Drop for RmSession {
    fn drop(&mut self) {
        // SAFETY: `self.handle` was initialized by `RmStartSession` and has not been ended yet.
        let _ = unsafe { RmEndSession(self.handle) };
    }
}

/// Returns the list of processes currently locking `path`.
pub fn find_locking_processes(path: &VfsPath) -> Result<Vec<LockingProcessInfo>, WinOsError> {
    let display = path.to_platform_display(true);
    let wide_path = to_wide_null(&display);

    let mut session_handle: u32 = 0;
    let mut session_key = [0u16; (CCH_RM_SESSION_KEY as usize) + 1];

    // SAFETY: `session_handle` and `session_key` are valid writable buffers matching API sizing.
    let start_err = unsafe {
        RmStartSession(
            &mut session_handle,
            0,
            windows::core::PWSTR(session_key.as_mut_ptr()),
        )
    };
    if start_err != ERROR_SUCCESS {
        return Err(WinOsError::Win32 {
            context: "RmStartSession".to_owned(),
            win32_code: start_err.0,
            message: format!("RmStartSession failed with code {}", start_err.0),
        });
    }
    let session = RmSession {
        handle: session_handle,
    };

    let files = [PCWSTR(wide_path.as_ptr())];
    // SAFETY: `files` points to a valid NUL-terminated UTF-16 string and `session.handle` is active.
    let reg_err = unsafe { RmRegisterResources(session.handle, Some(&files), None, None) };
    if reg_err != ERROR_SUCCESS {
        return Err(WinOsError::Win32 {
            context: format!("RmRegisterResources for {path}"),
            win32_code: reg_err.0,
            message: format!("RmRegisterResources failed with code {}", reg_err.0),
        });
    }

    let mut needed: u32 = 0;
    let mut count: u32 = 0;
    let mut reboot_reasons: u32 = 0;

    // SAFETY: Query buffer size with `None` array.
    let probe = unsafe {
        RmGetList(
            session.handle,
            &mut needed,
            &mut count,
            None,
            &mut reboot_reasons,
        )
    };

    if probe == ERROR_SUCCESS && needed == 0 {
        return Ok(Vec::new());
    }
    if probe != ERROR_MORE_DATA && probe != ERROR_SUCCESS {
        return Err(WinOsError::Win32 {
            context: "RmGetList probe".to_owned(),
            win32_code: probe.0,
            message: format!("RmGetList probe failed with code {}", probe.0),
        });
    }

    let mut infos = vec![RM_PROCESS_INFO::default(); needed as usize];
    count = needed;

    // SAFETY: `infos` has length `count` matching the queried size.
    let fetch = unsafe {
        RmGetList(
            session.handle,
            &mut needed,
            &mut count,
            Some(infos.as_mut_ptr()),
            &mut reboot_reasons,
        )
    };
    if fetch != ERROR_SUCCESS {
        return Err(WinOsError::Win32 {
            context: "RmGetList fetch".to_owned(),
            win32_code: fetch.0,
            message: format!("RmGetList fetch failed with code {}", fetch.0),
        });
    }

    let mut result = Vec::with_capacity(count as usize);
    for info in infos.into_iter().take(count as usize) {
        let app_name = utf16_z_to_string(&info.strAppName);
        let svc = utf16_z_to_string(&info.strServiceShortName);
        result.push(LockingProcessInfo {
            pid: info.Process.dwProcessId,
            app_name,
            service_name: if svc.is_empty() { None } else { Some(svc) },
        });
    }
    Ok(result)
}

fn utf16_z_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}
