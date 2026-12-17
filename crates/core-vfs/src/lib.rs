#![forbid(unsafe_code)]

//! Async VFS trait layer + LocalVfs + StalledVfs (for isolation torture tests).
//!
//! Hard invariants:
//! - `#![forbid(unsafe_code)]`
//! - All blocking OS calls run on `tokio::task::spawn_blocking` with cooperative cancellation tokens.
//! - Per-pane isolation: each pane owns its own `CancellationToken` so a stalled share in Pane A
//!   can never block or delay Pane B.

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use core_model::{DirectorySnapshot, FileId, VfsPath};
use thiserror::Error;
use tokio_util::sync::CancellationToken;

mod archive;

pub use archive::read_archive_entry_head_sync;

/// Boxed future alias for object-safe async VFS methods.
pub type VfsFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, VfsError>> + Send + 'a>>;

/// Structured VFS domain errors.
#[derive(Debug, Error)]
pub enum VfsError {
    #[error("operation cancelled")]
    Cancelled,
    #[error("invalid path: {0}")]
    InvalidPath(String),
    #[error("file locked by: {0}")]
    Locked(String),
    #[error("os error ({code:#010x}): {message}")]
    Os { code: u32, message: String },
    #[error("task join failure: {0}")]
    TaskJoin(String),
}

/// Object-safe async Virtual Filesystem backend trait.
pub trait VfsBackend: Send + Sync + std::fmt::Debug {
    /// Lists a directory into a data-oriented SoA `DirectorySnapshot`.
    fn list_dir<'a>(
        &'a self,
        path: &'a VfsPath,
        cancel: CancellationToken,
    ) -> VfsFuture<'a, DirectorySnapshot>;

    /// Queries the persistent OS-agnostic `FileId` (for symlink cycle detection & thumbnail keys).
    fn query_file_id<'a>(&'a self, path: &'a VfsPath) -> VfsFuture<'a, FileId>;

    /// Renames an entry within its parent directory.
    fn rename<'a>(&'a self, from: &'a VfsPath, new_name: &'a str) -> VfsFuture<'a, VfsPath>;

    /// Opens a file with the platform default application (executed off the UI thread).
    fn open_default<'a>(&'a self, path: &'a VfsPath) -> VfsFuture<'a, ()>;
}

/// Summary of a mounted storage volume exposed to OS-agnostic layers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeInfo {
    pub path: VfsPath,
    pub label: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub is_removable: bool,
    pub is_network: bool,
}

/// Local filesystem backend delegating to `os-win` on Windows (and portable fallback on POSIX).
#[derive(Debug, Default, Clone)]
pub struct LocalVfs;

impl LocalVfs {
    pub fn new() -> Self {
        Self
    }

    /// Asynchronously enumerates mounted drives with capacity bars (never blocks UI thread).
    pub async fn list_volumes(&self) -> Vec<VolumeInfo> {
        tokio::task::spawn_blocking(list_volumes_platform_sync)
            .await
            .unwrap_or_default()
    }

    /// Asynchronously queries `(free_bytes, total_bytes)` for `path`.
    pub async fn query_volume_space(&self, path: &VfsPath) -> Option<(u64, u64)> {
        let p = path.clone();
        tokio::task::spawn_blocking(move || query_volume_space_platform_sync(&p))
            .await
            .ok()
            .flatten()
    }

    /// Asynchronously launches a shell (`cmd`, `wt`, `pwsh`) in `cwd`.
    pub async fn launch_terminal(&self, shell: &str, cwd: &VfsPath) -> Result<(), VfsError> {
        let sh = shell.to_owned();
        let dir = cwd.clone();
        match tokio::task::spawn_blocking(move || launch_terminal_platform_sync(&sh, &dir)).await {
            Ok(res) => res,
            Err(err) => Err(VfsError::TaskJoin(err.to_string())),
        }
    }
}

impl VfsBackend for LocalVfs {
    fn list_dir<'a>(
        &'a self,
        path: &'a VfsPath,
        cancel: CancellationToken,
    ) -> VfsFuture<'a, DirectorySnapshot> {
        let path_owned = path.clone();
        Box::pin(async move {
            if cancel.is_cancelled() {
                return Err(VfsError::Cancelled);
            }

            let atomic_cancel = Arc::new(AtomicBool::new(false));
            let atomic_for_watcher = Arc::clone(&atomic_cancel);
            let cancel_for_watcher = cancel.clone();
            let watcher = tokio::spawn(async move {
                cancel_for_watcher.cancelled().await;
                atomic_for_watcher.store(true, Ordering::Relaxed);
            });

            let atomic_for_blocking = Arc::clone(&atomic_cancel);
            let join_res = tokio::task::spawn_blocking(move || {
                if path_owned.is_archive() {
                    archive::list_archive_dir_sync(&path_owned, &atomic_for_blocking)
                } else {
                    list_dir_platform_sync(&path_owned, &atomic_for_blocking)
                }
            })
            .await;

            watcher.abort();

            match join_res {
                Ok(res) => res,
                Err(err) => Err(VfsError::TaskJoin(err.to_string())),
            }
        })
    }

    fn query_file_id<'a>(&'a self, path: &'a VfsPath) -> VfsFuture<'a, FileId> {
        let path_owned = path.clone();
        Box::pin(async move {
            let join_res =
                tokio::task::spawn_blocking(move || query_file_id_platform_sync(&path_owned)).await;
            match join_res {
                Ok(res) => res,
                Err(err) => Err(VfsError::TaskJoin(err.to_string())),
            }
        })
    }

    fn rename<'a>(&'a self, from: &'a VfsPath, new_name: &'a str) -> VfsFuture<'a, VfsPath> {
        let from_owned = from.clone();
        let new_name_owned = new_name.to_owned();
        Box::pin(async move {
            let Some(parent) = from_owned.parent() else {
                return Err(VfsError::InvalidPath(from_owned.as_canonical_string()));
            };
            if !valid_leaf(&new_name_owned) {
                return Err(VfsError::InvalidPath(new_name_owned));
            }
            let to = parent.join(&new_name_owned);
            let to_clone = to.clone();
            let join_res =
                tokio::task::spawn_blocking(move || rename_platform_sync(&from_owned, &to_clone))
                    .await;
            match join_res {
                Ok(Ok(())) => Ok(to),
                Ok(Err(err)) => Err(err),
                Err(err) => Err(VfsError::TaskJoin(err.to_string())),
            }
        })
    }

    fn open_default<'a>(&'a self, path: &'a VfsPath) -> VfsFuture<'a, ()> {
        let path_owned = path.clone();
        Box::pin(async move {
            let join_res =
                tokio::task::spawn_blocking(move || open_default_platform_sync(&path_owned)).await;
            match join_res {
                Ok(res) => res,
                Err(err) => Err(VfsError::TaskJoin(err.to_string())),
            }
        })
    }
}

#[cfg(windows)]
fn map_win_err(err: os_win::WinOsError) -> VfsError {
    match err {
        os_win::WinOsError::Cancelled => VfsError::Cancelled,
        os_win::WinOsError::InvalidPath(p) => VfsError::InvalidPath(p),
        os_win::WinOsError::SharingViolation { processes, .. } => {
            let names: Vec<String> = processes
                .into_iter()
                .map(|p| format!("{} (PID {})", p.app_name, p.pid))
                .collect();
            VfsError::Locked(if names.is_empty() {
                "unknown process".to_owned()
            } else {
                names.join(", ")
            })
        }
        os_win::WinOsError::Win32 {
            context,
            win32_code,
            message,
        } => VfsError::Os {
            code: win32_code,
            message: format!("{context}: {message}"),
        },
    }
}

#[cfg(windows)]
fn list_dir_platform_sync(
    path: &VfsPath,
    cancel: &AtomicBool,
) -> Result<DirectorySnapshot, VfsError> {
    os_win::enumerate_directory_sync(path, cancel).map_err(map_win_err)
}

#[cfg(windows)]
fn query_file_id_platform_sync(path: &VfsPath) -> Result<FileId, VfsError> {
    os_win::query_file_id_sync(path).map_err(map_win_err)
}

#[cfg(windows)]
fn rename_platform_sync(from: &VfsPath, to: &VfsPath) -> Result<(), VfsError> {
    os_win::rename_path_sync(from, to).map_err(map_win_err)
}

#[cfg(windows)]
fn open_default_platform_sync(path: &VfsPath) -> Result<(), VfsError> {
    os_win::shell_open_path(path).map_err(map_win_err)
}

#[cfg(windows)]
fn list_volumes_platform_sync() -> Vec<VolumeInfo> {
    os_win::enumerate_drives_detailed_sync()
        .into_iter()
        .map(|d| VolumeInfo {
            path: d.path,
            label: d.label,
            total_bytes: d.total_bytes,
            free_bytes: d.free_bytes,
            is_removable: d.is_removable,
            is_network: d.is_network,
        })
        .collect()
}

#[cfg(windows)]
fn query_volume_space_platform_sync(path: &VfsPath) -> Option<(u64, u64)> {
    os_win::query_volume_space_sync(path)
}

#[cfg(windows)]
fn launch_terminal_platform_sync(shell: &str, cwd: &VfsPath) -> Result<(), VfsError> {
    os_win::launch_terminal_in_dir(shell, cwd).map_err(map_win_err)
}

#[cfg(not(windows))]
fn list_dir_platform_sync(
    path: &VfsPath,
    cancel: &AtomicBool,
) -> Result<DirectorySnapshot, VfsError> {
    use std::time::UNIX_EPOCH;

    use core_model::{
        CloudStatus, DirectorySnapshotBuilder, EntryFlags, EntryKind, SnapshotEntryInput,
    };

    if path.is_virtual() {
        let mut builder = DirectorySnapshotBuilder::with_capacity(VfsPath::volumes_root(), 8);
        for vol in list_volumes_platform_sync() {
            builder.push(SnapshotEntryInput {
                name: &vol.path.as_canonical_string(),
                file_id: FileId::INVALID,
                kind: EntryKind::Volume,
                size: vol.total_bytes,
                modified_ns: 0,
                created_ns: 0,
                flags: EntryFlags::empty(),
                cloud_status: CloudStatus::Local,
            });
        }
        return Ok(builder.build());
    }

    let os_path = path.to_platform_display(false);
    let read_dir = std::fs::read_dir(&os_path).map_err(|e| VfsError::Os {
        code: e.raw_os_error().unwrap_or(0) as u32,
        message: e.to_string(),
    })?;
    let mut builder = DirectorySnapshotBuilder::with_capacity(path.clone(), 128);
    for entry in read_dir {
        if cancel.load(Ordering::Relaxed) {
            return Err(VfsError::Cancelled);
        }
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let kind = if meta.file_type().is_symlink() {
            if std::fs::metadata(entry.path()).is_ok_and(|target| target.is_dir()) {
                EntryKind::Junction
            } else {
                EntryKind::Symlink
            }
        } else if meta.is_dir() {
            EntryKind::Directory
        } else {
            EntryKind::File
        };
        let flags = if name.starts_with('.') {
            EntryFlags::HIDDEN
        } else {
            EntryFlags::empty()
        };
        let modified_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_nanos()).ok())
            .unwrap_or(0);
        let created_ns = meta
            .created()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .and_then(|d| i64::try_from(d.as_nanos()).ok())
            .unwrap_or(0);
        let file_id = unix_file_id(&meta);
        builder.push(SnapshotEntryInput {
            name: &name,
            file_id,
            kind,
            size: meta.len(),
            modified_ns,
            created_ns,
            flags,
            cloud_status: CloudStatus::Local,
        });
    }
    Ok(builder.build())
}

#[cfg(unix)]
fn unix_file_id(meta: &std::fs::Metadata) -> FileId {
    use std::os::unix::fs::MetadataExt;
    FileId::new(meta.dev(), u128::from(meta.ino()))
}

#[cfg(all(not(windows), not(unix)))]
fn unix_file_id(_meta: &std::fs::Metadata) -> FileId {
    FileId::INVALID
}

#[cfg(not(windows))]
fn query_file_id_platform_sync(path: &VfsPath) -> Result<FileId, VfsError> {
    let meta =
        std::fs::symlink_metadata(path.to_platform_display(false)).map_err(|e| VfsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
    Ok(unix_file_id(&meta))
}

#[cfg(not(windows))]
fn rename_platform_sync(from: &VfsPath, to: &VfsPath) -> Result<(), VfsError> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use rustix::fs::{renameat_with, RenameFlags, CWD};
        renameat_with(
            CWD,
            from.to_platform_display(false),
            CWD,
            to.to_platform_display(false),
            RenameFlags::NOREPLACE,
        )
        .map_err(|e| VfsError::Os {
            code: e.raw_os_error() as u32,
            message: e.to_string(),
        })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    Err(VfsError::InvalidPath(format!(
        "No exclusive rename support for {from} to {to}"
    )))
}

#[cfg(not(windows))]
fn open_default_platform_sync(path: &VfsPath) -> Result<(), VfsError> {
    let target = path.to_platform_display(false);
    #[cfg(target_os = "macos")]
    let program = "/usr/bin/open";
    #[cfg(not(target_os = "macos"))]
    let program = "xdg-open";

    std::process::Command::new(program)
        .arg(&target)
        .spawn()
        .map(|_| ())
        .map_err(|e| VfsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })
}

#[cfg(not(windows))]
fn list_volumes_platform_sync() -> Vec<VolumeInfo> {
    let mut out = vec![VolumeInfo {
        path: VfsPath::from_raw("/"),
        label: "Macintosh HD".to_owned(),
        total_bytes: 0,
        free_bytes: 0,
        is_removable: false,
        is_network: false,
    }];
    #[cfg(target_os = "macos")]
    if let Ok(rd) = std::fs::read_dir("/Volumes") {
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let full = format!("/Volumes/{name}");
            // Skip macOS's `/Volumes/Macintosh HD` symlink pointing to `/` so root volume isn't duplicated.
            if std::fs::read_link(&full).is_ok_and(|target| target == std::path::Path::new("/")) {
                continue;
            }
            let (free_bytes, total_bytes) =
                query_volume_space_platform_sync(&VfsPath::from_raw(&full)).unwrap_or((0, 0));
            out.push(VolumeInfo {
                path: VfsPath::from_raw(&full),
                label: name,
                total_bytes,
                free_bytes,
                is_removable: true,
                is_network: false,
            });
        }
    }
    if let Some((free_bytes, total_bytes)) =
        query_volume_space_platform_sync(&VfsPath::from_raw("/"))
    {
        if let Some(root) = out.first_mut() {
            root.free_bytes = free_bytes;
            root.total_bytes = total_bytes;
        }
    }
    out
}

#[cfg(not(windows))]
fn query_volume_space_platform_sync(path: &VfsPath) -> Option<(u64, u64)> {
    let target = path.to_platform_display(false);
    let output = std::process::Command::new("df")
        .args(["-k", &target])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let data_line = text.lines().nth(1)?;
    let cols: Vec<&str> = data_line.split_whitespace().collect();
    let total_kb: u64 = cols.get(1)?.parse().ok()?;
    let avail_kb: u64 = cols.get(3)?.parse().ok()?;
    Some((avail_kb.saturating_mul(1024), total_kb.saturating_mul(1024)))
}

#[cfg(not(windows))]
fn launch_terminal_platform_sync(_shell: &str, cwd: &VfsPath) -> Result<(), VfsError> {
    let dir = cwd.to_platform_display(false);
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-a", "Terminal", &dir])
            .spawn()
            .map(|_| ())
            .map_err(|e| VfsError::Os {
                code: e.raw_os_error().unwrap_or(0) as u32,
                message: e.to_string(),
            })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = dir;
        Ok(())
    }
}

/// Simulated slow/stalled VFS wrapper (e.g., 15-second unresponsive SMB share) for isolation tests.
#[derive(Debug)]
pub struct StalledVfs<B: VfsBackend> {
    inner: B,
    stall_duration: Duration,
}

impl<B: VfsBackend> StalledVfs<B> {
    pub fn new(inner: B, stall_duration: Duration) -> Self {
        Self {
            inner,
            stall_duration,
        }
    }
}

impl<B: VfsBackend> VfsBackend for StalledVfs<B> {
    fn list_dir<'a>(
        &'a self,
        path: &'a VfsPath,
        cancel: CancellationToken,
    ) -> VfsFuture<'a, DirectorySnapshot> {
        let stall = self.stall_duration;
        Box::pin(async move {
            tokio::select! {
                () = cancel.cancelled() => Err(VfsError::Cancelled),
                () = tokio::time::sleep(stall) => self.inner.list_dir(path, cancel).await,
            }
        })
    }

    fn query_file_id<'a>(&'a self, path: &'a VfsPath) -> VfsFuture<'a, FileId> {
        self.inner.query_file_id(path)
    }

    fn rename<'a>(&'a self, from: &'a VfsPath, new_name: &'a str) -> VfsFuture<'a, VfsPath> {
        self.inner.rename(from, new_name)
    }

    fn open_default<'a>(&'a self, path: &'a VfsPath) -> VfsFuture<'a, ()> {
        self.inner.open_default(path)
    }
}
#[tokio::test]
async fn rename_requires_a_leaf_and_no_replacement() -> Result<(), Box<dyn std::error::Error>> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("nested");
    std::fs::create_dir(&dir)?;
    let src = dir.join("src");
    std::fs::write(&src, b"original")?;
    std::fs::write(dir.join("occupied"), b"other")?;
    let path = VfsPath::from_raw(&src.to_string_lossy());
    for name in [
        "child/leaf",
        "../escape",
        "child\\leaf",
        "occupied",
        "src:stream",
    ] {
        let result = LocalVfs::new().rename(&path, name).await;
        if name == "occupied" {
            assert!(result.is_err())
        } else {
            assert!(matches!(result, Err(VfsError::InvalidPath(_))), "{name}")
        }
    }
    assert_eq!(std::fs::read(src)?, b"original");
    assert_eq!(std::fs::read(dir.join("occupied"))?, b"other");
    Ok(())
}

pub fn valid_leaf(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && !name
            .chars()
            .any(|c| c.is_control() || "/\\:<>?*|\"".contains(c))
}
