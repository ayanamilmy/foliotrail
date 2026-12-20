//! Isolated Windows OS engineering layer for FolioTrail.
//!
//! Hard invariants (AGENTS.md §4):
//! - ONLY crate permitted to call Win32 filesystem, NTFS, Restart Manager, or Shell APIs.
//! - All `unsafe` blocks are wrapped in safe RAII abstractions with explicit `// SAFETY:` comments.
//! - All paths are normalized to extended-length `\\?\` (or `\\?\UNC\`) before Win32 calls.
//! - Read-only enumeration NEVER hydrates CfApi cloud placeholders or mutates `LastAccessTime`.

#[cfg(windows)]
pub mod dialog_assistant;
#[cfg(windows)]
pub mod drop_files;
#[cfg(windows)]
pub mod elevation;
#[cfg(windows)]
pub mod guarded;
pub mod ipc;
pub mod path;
pub mod temp_files;

#[cfg(windows)]
pub mod everything;
#[cfg(windows)]
pub mod fs;
#[cfg(windows)]
pub mod ops;
#[cfg(windows)]
pub mod restart_manager;
#[cfg(windows)]
pub mod watch;

use thiserror::Error;

/// Structured Windows OS error preserving raw `WIN32_ERROR` / `HRESULT` codes.
#[derive(Debug, Error)]
pub enum WinOsError {
    #[error("{context} (Win32 error {win32_code:#010x}): {message}")]
    Win32 {
        context: String,
        win32_code: u32,
        message: String,
    },
    #[error("file is locked by {processes:?} (Win32 error {win32_code:#010x})")]
    SharingViolation {
        win32_code: u32,
        processes: Vec<LockingProcessInfo>,
    },
    #[error("invalid path: {0}")]
    InvalidPath(String),
    #[error("operation cancelled")]
    Cancelled,
}

/// Process information reported by the Windows Restart Manager API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockingProcessInfo {
    pub pid: u32,
    pub app_name: String,
    pub service_name: Option<String>,
}

pub use path::to_extended_win32_path;

#[cfg(windows)]
pub use everything::{is_everything_running, query_everything_cli};
#[cfg(windows)]
pub use fs::{
    compare_names_natural, enumerate_directory_sync, enumerate_drives_detailed_sync,
    enumerate_volumes_sync, launch_terminal_in_dir, query_file_id_sync,
    query_path_file_identity_sync, query_path_free_space_sync, query_volume_space_sync,
    rename_path_sync, shell_open_path, DriveInfo,
};
#[cfg(windows)]
pub use ops::{
    copy_file_chunked_sync, create_dir_sync, delete_permanent_sync, is_dir_sync, move_path_sync,
    open_properties_dialog, path_exists_sync, read_file_head_sync, trash_path_sync,
};
#[cfg(windows)]
pub use restart_manager::find_locking_processes;
#[cfg(windows)]
pub use watch::{start_directory_watcher, WinDirWatcher, WinWatchEvent};

#[cfg(not(windows))]
pub fn compare_names_natural(a: &str, b: &str) -> std::cmp::Ordering {
    core_model::natural_cmp(a, b)
}

#[cfg(windows)]
pub fn archive_reader() -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = std::process::Command::new(
        std::path::PathBuf::from(
            std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into()),
        )
        .join(r"System32\tar.exe"),
    );
    cmd.creation_flags(0x08000000);
    cmd
}

#[cfg(windows)]
pub use ops::conflict_choice;
