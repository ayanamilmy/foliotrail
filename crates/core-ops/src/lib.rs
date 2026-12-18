#![forbid(unsafe_code)]

//! High-throughput async file operations engine, conflict resolver, CycleGuard, and WAL Undo/Redo.
//!
//! Hard invariants (`AGENTS.md` 搂4.1):
//! - `#![forbid(unsafe_code)]`
//! - Never uses naive single-threaded `std::fs::copy`; streams via 1 MiB reusable buffers on
//!   worker threads with live progress, cooperative cancellation, timestamp preservation,
//!   `(VolumeSerialNumber, FileId)` cycle detection, and Restart Manager locked-file diagnostics.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use core_model::{FileId, VfsPath};
use thiserror::Error;
use tokio_util::sync::CancellationToken;
pub mod consolidate;
pub mod queue;
mod receipt;
pub use receipt::Created;
mod history;
pub use history::{Ticket, TransferMode, UndoJournal};

/// Errors emitted by transactional file operations.
#[derive(Debug, Error)]
pub enum OpsError {
    #[error("unsafe undo refused: {0}")]
    Unsafe(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("file is locked by {summary}: {path}")]
    FileLocked {
        path: VfsPath,
        summary: String,
        locking_processes: Vec<LockingProcess>,
    },
    #[error("cycle detected while traversing {path}")]
    CycleDetected { path: VfsPath, file_id: FileId },
    #[error("operation cancelled")]
    Cancelled,
    #[error("nothing to undo")]
    NothingToUndo,
    #[error("nothing to redo")]
    NothingToRedo,
    #[error("invalid path: {0}")]
    InvalidPath(String),
    #[error("os error ({code:#010x}): {message}")]
    Os { code: u32, message: String },
    #[error("vfs error: {0}")]
    Vfs(#[from] core_vfs::VfsError),
}

/// Process holding a lock on a file (sourced from Restart Manager on Windows).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockingProcess {
    pub pid: u32,
    pub app_name: String,
    pub service_name: Option<String>,
}

/// Conflict resolution strategy for copy/move operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictPolicy {
    Ask,
    KeepBoth,
    Overwrite,
    Skip,
}

/// Live progress snapshot emitted by async copy/move jobs for the Status Bar & Transfer Drawer.
#[derive(Debug, Clone)]
pub struct TransferProgress {
    pub job_id: u64,
    pub title: String,
    pub subtitle: String,
    pub progress: f32,
    pub bytes_per_sec: u64,
    pub finished: bool,
}

/// A single recorded WAL mutation entry for cross-folder `Ctrl+Z` / `Ctrl+Y`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum WalEntry {
    Rename { from: VfsPath, to: VfsPath },
    BatchRename { pairs: Vec<(VfsPath, VfsPath)> },
    Move { pairs: Vec<(VfsPath, VfsPath)> },
    Copy { created: Vec<Created> },
    CreateDir { path: Created },
}

impl WalEntry {
    pub fn describe(&self) -> String {
        match self {
            Self::Rename { from, to } => {
                format!("Rename {} -> {}", from.file_name(), to.file_name())
            }
            Self::BatchRename { pairs } => format!("Batch rename {} item(s)", pairs.len()),
            Self::Move { pairs } => format!("Move {} item(s)", pairs.len()),
            Self::Copy { created } => format!("Copy {} item(s)", created.len()),
            Self::CreateDir { path } => format!("New folder {}", path.file_name()),
        }
    }
}

/// Cycle detector tracking `(volume_id, file_id)` pairs during recursive walks.
#[derive(Debug, Default)]
pub struct CycleGuard {
    visited: std::collections::HashSet<FileId>,
}

impl CycleGuard {
    pub fn new() -> Self {
        Self::default()
    }

    /// Marks `file_id` as visited; returns `Err(OpsError::CycleDetected)` if already seen.
    pub fn enter(&mut self, path: &VfsPath, file_id: FileId) -> Result<(), OpsError> {
        if file_id.is_valid() && !self.visited.insert(file_id) {
            return Err(OpsError::CycleDetected {
                path: path.clone(),
                file_id,
            });
        }
        Ok(())
    }
}

/// Resolves destination filename conflicts cleanly without silent overwrite.
pub fn resolve_conflict_path(
    dest_dir: &VfsPath,
    file_name: &str,
    policy: ConflictPolicy,
) -> Option<VfsPath> {
    let initial = dest_dir.join(file_name);
    if !path_exists(&initial) {
        return Some(initial);
    }
    match policy {
        ConflictPolicy::Skip | ConflictPolicy::Ask => None,
        ConflictPolicy::Overwrite => Some(initial),
        ConflictPolicy::KeepBoth => {
            let (stem, ext) = split_stem_ext(file_name);
            for n in 1u32..10_000 {
                let candidate_name = if ext.is_empty() {
                    format!("{stem} ({n})")
                } else {
                    format!("{stem} ({n}).{ext}")
                };
                let candidate = dest_dir.join(&candidate_name);
                if !path_exists(&candidate) {
                    return Some(candidate);
                }
            }
            None
        }
    }
}

fn split_stem_ext(name: &str) -> (&str, &str) {
    if let Some(dot) = name.rfind('.') {
        if dot > 0 && dot + 1 < name.len() {
            return (&name[..dot], &name[dot + 1..]);
        }
    }
    (name, "")
}

/// Creates a unique new folder (`New Folder`, `New Folder (2)`, ...) asynchronously.
pub async fn create_unique_folder(parent: VfsPath, base_name: String) -> Result<Created, OpsError> {
    tokio::task::spawn_blocking(move || {
        if !core_vfs::valid_leaf(&base_name) {
            return Err(OpsError::InvalidPath(base_name));
        }
        let target = resolve_conflict_path(&parent, &base_name, ConflictPolicy::KeepBoth)
            .ok_or_else(|| OpsError::InvalidPath(parent.as_canonical_string()))?;
        create_dir_platform(&target)?;
        Created::empty(target)
    })
    .await
    .map_err(|e| OpsError::Os {
        code: 0,
        message: e.to_string(),
    })?
}

/// Sends items to the OS Recycle Bin asynchronously (never falls back to permanent delete).
pub async fn trash_items(paths: Vec<VfsPath>) -> Result<usize, OpsError> {
    tokio::task::spawn_blocking(move || {
        let mut count = 0usize;
        for p in &paths {
            trash_platform(p)?;
            count += 1;
        }
        Ok(count)
    })
    .await
    .map_err(|e| OpsError::Os {
        code: 0,
        message: e.to_string(),
    })?
}

/// Permanently deletes files/directories recursively with `CycleGuard`.
pub async fn delete_permanent_items(paths: Vec<VfsPath>) -> Result<usize, OpsError> {
    tokio::task::spawn_blocking(move || {
        let mut count = 0usize;
        let mut guard = CycleGuard::new();
        for p in &paths {
            delete_recursive_platform(p, &mut guard)?;
            count += 1;
        }
        Ok(count)
    })
    .await
    .map_err(|e| OpsError::Os {
        code: 0,
        message: e.to_string(),
    })?
}

/// Asynchronously copies files & directory trees with 1 MiB streaming buffers, `CycleGuard`,
/// conflict auto-naming, cooperative cancellation, and live throughput progress reporting.
pub async fn copy_items<F>(
    job_id: u64,
    sources: Vec<VfsPath>,
    dest_dir: VfsPath,
    policy: ConflictPolicy,
    cancel: CancellationToken,
    on_progress: F,
) -> Result<Vec<Created>, OpsError>
where
    F: Fn(TransferProgress) + Send + Sync + 'static,
{
    let atomic_cancel = Arc::new(AtomicBool::new(cancel.is_cancelled()));
    let cancel_flag = Arc::clone(&atomic_cancel);
    let cancel_token = cancel.clone();
    let cancel_watcher = tokio::spawn(async move {
        cancel_token.cancelled().await;
        cancel_flag.store(true, Ordering::Relaxed);
    });

    let flag_blocking = Arc::clone(&atomic_cancel);
    let res = tokio::task::spawn_blocking(move || {
        let total_items = sources.len();
        let title = format!("Copying {total_items} item(s) to {}", dest_dir.file_name());
        let start = Instant::now();
        let mut bytes_done: u64 = 0;
        let mut created = Vec::with_capacity(total_items);
        let mut guard = CycleGuard::new();

        for (idx, src) in sources.iter().enumerate() {
            if flag_blocking.load(Ordering::Relaxed) {
                return Err(OpsError::Cancelled);
            }
            let Some(dst) = resolve_conflict_path(&dest_dir, src.file_name(), policy) else {
                continue;
            };
            receipt::check_destination(src, &dest_dir)?;
            let stage = dest_dir.join(&format!(".foliotrail-part-{}", uuid::Uuid::new_v4()));
            copy_entry_recursive(src, &stage, &mut guard, &flag_blocking, &mut |chunk| {
                bytes_done = bytes_done.saturating_add(chunk);
                let elapsed = start.elapsed().as_secs_f64().max(0.01);
                let bps = (bytes_done as f64 / elapsed) as u64;
                let frac = ((idx as f32 + 0.5) / total_items.max(1) as f32).clamp(0.05, 0.98);
                on_progress(TransferProgress {
                    job_id,
                    title: title.clone(),
                    subtitle: src.file_name().to_owned(),
                    progress: frac,
                    bytes_per_sec: bps,
                    finished: false,
                });
            })?;
            let verified = Created::copied(stage, src)?;
            if cancel.is_cancelled() {
                return Err(OpsError::Cancelled);
            }
            created.push(verified.publish(dst)?);
        }

        let elapsed = start.elapsed().as_secs_f64().max(0.01);
        on_progress(TransferProgress {
            job_id,
            title,
            subtitle: "Completed".to_owned(),
            progress: 1.0,
            bytes_per_sec: (bytes_done as f64 / elapsed) as u64,
            finished: true,
        });
        Ok(created)
    })
    .await;

    cancel_watcher.abort();
    match res {
        Ok(inner) => inner,
        Err(e) => Err(OpsError::Os {
            code: 0,
            message: e.to_string(),
        }),
    }
}

/// Asynchronously moves files/directories to `dest_dir` (returns `(from, to)` pairs for WAL Undo).
pub async fn move_items<F>(
    job_id: u64,
    sources: Vec<VfsPath>,
    dest_dir: VfsPath,
    policy: ConflictPolicy,
    cancel: CancellationToken,
    on_progress: F,
) -> Result<Vec<(VfsPath, VfsPath)>, OpsError>
where
    F: Fn(TransferProgress) + Send + Sync + 'static,
{
    let atomic_cancel = Arc::new(AtomicBool::new(cancel.is_cancelled()));
    let cancel_flag = Arc::clone(&atomic_cancel);
    let cancel_token = cancel.clone();
    let cancel_watcher = tokio::spawn(async move {
        cancel_token.cancelled().await;
        cancel_flag.store(true, Ordering::Relaxed);
    });

    let flag_blocking = Arc::clone(&atomic_cancel);
    let res = tokio::task::spawn_blocking(move || {
        let total = sources.len();
        let title = format!("Moving {total} item(s) to {}", dest_dir.file_name());
        let mut pairs = Vec::with_capacity(total);

        for (idx, src) in sources.iter().enumerate() {
            if flag_blocking.load(Ordering::Relaxed) {
                return Err(OpsError::Cancelled);
            }
            if src.parent().as_ref() == Some(&dest_dir) {
                continue;
            }
            let Some(dst) = resolve_conflict_path(&dest_dir, src.file_name(), policy) else {
                continue;
            };
            receipt::check_destination(src, &dest_dir)?;
            move_platform(src, &dst)?;
            pairs.push((src.clone(), dst));
            on_progress(TransferProgress {
                job_id,
                title: title.clone(),
                subtitle: src.file_name().to_owned(),
                progress: ((idx + 1) as f32 / total.max(1) as f32).clamp(0.0, 1.0),
                bytes_per_sec: 0,
                finished: idx + 1 == total,
            });
        }
        Ok(pairs)
    })
    .await;

    cancel_watcher.abort();
    match res {
        Ok(inner) => inner,
        Err(e) => Err(OpsError::Os {
            code: 0,
            message: e.to_string(),
        }),
    }
}

/// Executes a WAL Undo transition on disk (`Ctrl+Z`).
pub async fn execute_wal_undo(entry: impl Into<Ticket>) -> Result<String, OpsError> {
    let ticket = entry.into();
    tokio::task::spawn_blocking(move || {
        let entry = ticket.start(false)?;
        let desc = entry.describe();
        match entry {
            WalEntry::Rename { from, to } => {
                move_platform(&to, &from)?;
            }
            WalEntry::BatchRename { pairs } => {
                let reversed: Vec<(VfsPath, VfsPath)> =
                    pairs.into_iter().rev().map(|(f, t)| (t, f)).collect();
                batch_rename_two_phase_sync(&reversed)?;
            }
            WalEntry::Move { pairs } => {
                for (from, to) in pairs.into_iter().rev() {
                    move_platform(&to, &from)?;
                }
            }
            WalEntry::CreateDir { path } => path.undo_dir()?,
            WalEntry::Copy { created } => receipt::relocate(&created, false)?,
        }
        ticket.commit()?;
        Ok(format!("Undone: {desc}"))
    })
    .await
    .map_err(|e| OpsError::Os {
        code: 0,
        message: e.to_string(),
    })?
}

/// Executes a WAL Redo transition on disk (`Ctrl+Y`).
pub async fn execute_wal_redo(entry: impl Into<Ticket>) -> Result<String, OpsError> {
    let ticket = entry.into();
    tokio::task::spawn_blocking(move || {
        let entry = ticket.start(true)?;
        let desc = entry.describe();
        match entry {
            WalEntry::Rename { from, to } => {
                move_platform(&from, &to)?;
            }
            WalEntry::BatchRename { pairs } => {
                batch_rename_two_phase_sync(&pairs)?;
            }
            WalEntry::Move { pairs } => {
                for (from, to) in pairs {
                    move_platform(&from, &to)?;
                }
            }
            WalEntry::CreateDir { path } => path.redo_dir()?,
            WalEntry::Copy { created } => receipt::relocate(&created, true)?,
        }
        ticket.commit()?;
        Ok(format!("Redone: {desc}"))
    })
    .await
    .map_err(|e| OpsError::Os {
        code: 0,
        message: e.to_string(),
    })?
}

/// Atomically batch-renames `(from, to)` pairs using a collision-free two-phase staging rename
/// so swap chains (`a -> b`, `b -> a`) and numeric shifts (`1 -> 2`, `2 -> 3`) never clobber data.
pub async fn batch_rename_items(
    pairs: Vec<(VfsPath, VfsPath)>,
) -> Result<Vec<(VfsPath, VfsPath)>, OpsError> {
    tokio::task::spawn_blocking(move || {
        let filtered: Vec<(VfsPath, VfsPath)> = pairs.into_iter().filter(|(f, t)| f != t).collect();
        if filtered.is_empty() {
            return Ok(Vec::new());
        }
        batch_rename_two_phase_sync(&filtered)?;
        Ok(filtered)
    })
    .await
    .map_err(|e| OpsError::Os {
        code: 0,
        message: e.to_string(),
    })?
}

fn batch_rename_two_phase_sync(pairs: &[(VfsPath, VfsPath)]) -> Result<(), OpsError> {
    use std::collections::HashSet;

    let sources: HashSet<VfsPath> = pairs.iter().map(|(f, _)| f.clone()).collect();
    if sources.len() != pairs.len()
        || pairs
            .iter()
            .any(|(_, to)| !core_vfs::valid_leaf(to.file_name()))
    {
        return Err(OpsError::InvalidPath(
            "duplicate source or unsafe target".into(),
        ));
    }
    let mut seen_targets: HashSet<VfsPath> = HashSet::with_capacity(pairs.len());
    for (from, to) in pairs {
        if !path_exists(from) {
            return Err(OpsError::InvalidPath(format!(
                "Source not found: {}",
                from.as_canonical_string()
            )));
        }
        if !seen_targets.insert(to.clone()) {
            return Err(OpsError::InvalidPath(format!(
                "Duplicate destination in batch rename: {}",
                to.file_name()
            )));
        }
        if path_exists(to) && !sources.contains(to) {
            return Err(OpsError::InvalidPath(format!(
                "Target already exists: {}",
                to.file_name()
            )));
        }
    }

    let mut staged: Vec<(VfsPath, VfsPath, VfsPath)> = Vec::with_capacity(pairs.len());
    let nonce = std::process::id();

    for (idx, (from, to)) in pairs.iter().enumerate() {
        let Some(parent) = from.parent() else {
            return Err(OpsError::InvalidPath(from.as_canonical_string()));
        };
        let mut temp = parent.join(&format!(".ft_batch_{nonce}_{idx}.tmp"));
        let mut salt = 0u32;
        while path_exists(&temp) {
            salt = salt.saturating_add(1);
            temp = parent.join(&format!(".ft_batch_{nonce}_{idx}_{salt}.tmp"));
        }
        if let Err(err) = move_platform(from, &temp) {
            for (orig_from, orig_temp, _) in staged.into_iter().rev() {
                let _ = move_platform(&orig_temp, &orig_from);
            }
            return Err(err);
        }
        staged.push((from.clone(), temp, to.clone()));
    }

    let mut committed: Vec<(VfsPath, VfsPath)> = Vec::with_capacity(staged.len());
    for (idx, (orig_from, temp, to)) in staged.iter().enumerate() {
        if let Err(err) = move_platform(temp, to) {
            for (c_from, c_to) in committed.into_iter().rev() {
                let _ = move_platform(&c_to, &c_from);
            }
            for (r_from, r_temp, _) in staged[idx..].iter().rev() {
                let _ = move_platform(r_temp, r_from);
            }
            return Err(err);
        }
        committed.push((orig_from.clone(), to.clone()));
    }

    Ok(())
}

/// Extracts a `.zip`, `.jar`, `.tar`, `.tgz`, or `.tar.gz` archive safely into `dest_dir`
/// with strict path-traversal (Zip-Slip) validation and live progress reporting.
pub async fn extract_archive<F>(
    job_id: u64,
    archive_path: VfsPath,
    dest_dir: VfsPath,
    cancel: CancellationToken,
    on_progress: F,
) -> Result<VfsPath, OpsError>
where
    F: Fn(TransferProgress) + Send + Sync + 'static,
{
    let atomic_cancel = Arc::new(AtomicBool::new(cancel.is_cancelled()));
    let cancel_flag = Arc::clone(&atomic_cancel);
    let cancel_token = cancel.clone();
    let cancel_watcher = tokio::spawn(async move {
        cancel_token.cancelled().await;
        cancel_flag.store(true, Ordering::Relaxed);
    });

    let flag_blocking = Arc::clone(&atomic_cancel);
    let res = tokio::task::spawn_blocking(move || {
        extract_archive_sync(
            job_id,
            &archive_path,
            &dest_dir,
            &flag_blocking,
            &on_progress,
        )
    })
    .await;

    cancel_watcher.abort();

    match res {
        Ok(r) => r,
        Err(e) => Err(OpsError::Os {
            code: 0,
            message: e.to_string(),
        }),
    }
}

fn extract_archive_sync<F>(
    job_id: u64,
    archive_path: &VfsPath,
    dest_dir: &VfsPath,
    cancel: &AtomicBool,
    on_progress: &F,
) -> Result<VfsPath, OpsError>
where
    F: Fn(TransferProgress),
{
    use std::io::{Read, Write};

    let os_archive = archive_path.to_platform_display(false);
    let os_dest = dest_dir.to_platform_display(false);
    ensure_plain_directory(std::path::Path::new(&os_dest))?;

    let title = format!("Extracting {}", archive_path.file_name());
    let start = Instant::now();
    let mut bytes_done: u64 = 0;
    let lower = os_archive.to_ascii_lowercase();

    if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") || lower.ends_with(".tar") {
        let file = std::fs::File::open(&os_archive).map_err(|e| OpsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
        let reader: Box<dyn Read> = if lower.ends_with(".tar") {
            Box::new(file)
        } else {
            Box::new(flate2::read::GzDecoder::new(file))
        };
        let mut archive = tar::Archive::new(reader);
        let entries = archive.entries().map_err(|e| OpsError::Os {
            code: 0,
            message: format!("TAR extract failed: {e}"),
        })?;
        for entry_res in entries {
            if cancel.load(Ordering::Relaxed) {
                return Err(OpsError::Cancelled);
            }
            let mut entry = entry_res.map_err(|e| OpsError::Os {
                code: 0,
                message: e.to_string(),
            })?;
            if !entry.header().entry_type().is_dir() && !entry.header().entry_type().is_file() {
                return Err(OpsError::Unsafe(
                    "unsupported TAR link or special entry".into(),
                ));
            }
            let rel = entry.path().map_err(|e| OpsError::Os {
                code: 0,
                message: e.to_string(),
            })?;
            let safe_rel = sanitize_relative_path(&rel.to_string_lossy())?;
            if safe_rel.as_os_str().is_empty() {
                continue;
            }
            let out_path = std::path::Path::new(&os_dest).join(&safe_rel);
            if entry.header().entry_type().is_dir() {
                ensure_plain_directory(std::path::Path::new(&out_path))?;
            } else if entry.header().entry_type().is_file() {
                if let Some(parent) = out_path.parent() {
                    ensure_plain_directory(std::path::Path::new(parent))?;
                }
                let mut out_file =
                    std::fs::File::create_new(&out_path).map_err(|e| OpsError::Os {
                        code: e.raw_os_error().unwrap_or(0) as u32,
                        message: e.to_string(),
                    })?;
                let mut chunk = [0; 65536];
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(OpsError::Cancelled);
                    }
                    let n = entry.read(&mut chunk)?;
                    if n == 0 {
                        break;
                    }
                    bytes_done = bytes_done.saturating_add(n as u64);
                    if bytes_done > 64 << 30 {
                        return Err(OpsError::Unsafe("64 GiB extraction limit".into()));
                    }
                    out_file.write_all(&chunk[..n])?;
                }
                let bps = (bytes_done as f64 / start.elapsed().as_secs_f64().max(0.01)) as u64;
                on_progress(TransferProgress {
                    job_id,
                    title: title.clone(),
                    subtitle: safe_rel.to_string_lossy().into_owned(),
                    progress: 0.5,
                    bytes_per_sec: bps,
                    finished: false,
                });
            }
        }
    } else {
        let file = std::fs::File::open(&os_archive).map_err(|e| OpsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| OpsError::Os {
            code: 0,
            message: format!("ZIP extract failed: {e}"),
        })?;
        let total = archive.len().max(1);
        let mut buf = vec![0u8; 256 * 1024];
        for idx in 0..archive.len() {
            if cancel.load(Ordering::Relaxed) {
                return Err(OpsError::Cancelled);
            }
            let mut entry = archive.by_index(idx).map_err(|e| OpsError::Os {
                code: 0,
                message: e.to_string(),
            })?;
            let safe_rel = sanitize_relative_path(entry.name())?;
            if safe_rel.as_os_str().is_empty() {
                continue;
            }
            let out_path = std::path::Path::new(&os_dest).join(&safe_rel);
            if entry.is_dir() || entry.name().ends_with('/') {
                ensure_plain_directory(std::path::Path::new(&out_path))?;
            } else {
                if let Some(parent) = out_path.parent() {
                    ensure_plain_directory(std::path::Path::new(parent))?;
                }
                let mut out_file =
                    std::fs::File::create_new(&out_path).map_err(|e| OpsError::Os {
                        code: e.raw_os_error().unwrap_or(0) as u32,
                        message: e.to_string(),
                    })?;
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        return Err(OpsError::Cancelled);
                    }
                    let n = entry.read(&mut buf).map_err(|e| OpsError::Os {
                        code: e.raw_os_error().unwrap_or(0) as u32,
                        message: e.to_string(),
                    })?;
                    if n == 0 {
                        break;
                    }
                    if bytes_done.saturating_add(n as u64) > 64 << 30 {
                        return Err(OpsError::Unsafe("64 GiB extraction limit".into()));
                    }
                    out_file.write_all(&buf[..n]).map_err(|e| OpsError::Os {
                        code: e.raw_os_error().unwrap_or(0) as u32,
                        message: e.to_string(),
                    })?;
                    bytes_done = bytes_done.saturating_add(n as u64);
                }
                let bps = (bytes_done as f64 / start.elapsed().as_secs_f64().max(0.01)) as u64;
                on_progress(TransferProgress {
                    job_id,
                    title: title.clone(),
                    subtitle: safe_rel.to_string_lossy().into_owned(),
                    progress: ((idx + 1) as f32 / total as f32).clamp(0.05, 0.99),
                    bytes_per_sec: bps,
                    finished: false,
                });
            }
        }
    }

    on_progress(TransferProgress {
        job_id,
        title,
        subtitle: "Complete".to_owned(),
        progress: 1.0,
        bytes_per_sec: 0,
        finished: true,
    });
    Ok(dest_dir.clone())
}

fn ensure_plain_directory(dir: &std::path::Path) -> Result<(), OpsError> {
    let path = VfsPath::from_raw(
        dir.to_str()
            .ok_or_else(|| OpsError::Unsafe("non-Unicode destination".into()))?,
    );
    if !dir.is_absolute() {
        return Err(OpsError::InvalidPath(path.as_canonical_string()));
    }
    if !dir.try_exists()? {
        let parent = dir
            .parent()
            .ok_or_else(|| OpsError::InvalidPath(path.as_canonical_string()))?;
        ensure_plain_directory(parent)?;
        std::fs::create_dir(dir)?;
    }
    receipt::check_path(&path)
}

fn sanitize_relative_path(raw: &str) -> Result<std::path::PathBuf, OpsError> {
    let normalized = raw.replace('\\', "/");
    let mut out = std::path::PathBuf::new();
    if normalized.starts_with('/')
        || normalized.len() > 32767
        || normalized.split('/').count() > 256
    {
        return Err(OpsError::InvalidPath(raw.into()));
    }
    for part in normalized.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        let stem = part
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        if part.ends_with(['.', ' '])
            || part
                .chars()
                .any(|c| c.is_control() || "<>:\"|?*".contains(c))
            || matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            || (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.chars().count() == 4
                && stem.ends_with(|c: char| c.is_numeric())
        {
            return Err(OpsError::InvalidPath(format!(
                "Blocked unsafe archive path: {raw}"
            )));
        }
        out.push(part);
    }
    Ok(out)
}

/// Compresses one or more files/folders into a ZIP archive asynchronously with `CycleGuard`
/// and live throughput progress reporting.
pub async fn compress_to_zip<F>(
    job_id: u64,
    sources: Vec<VfsPath>,
    dest_zip: VfsPath,
    cancel: CancellationToken,
    on_progress: F,
) -> Result<Created, OpsError>
where
    F: Fn(TransferProgress) + Send + Sync + 'static,
{
    let atomic_cancel = Arc::new(AtomicBool::new(cancel.is_cancelled()));
    let cancel_flag = Arc::clone(&atomic_cancel);
    let cancel_token = cancel.clone();
    let cancel_watcher = tokio::spawn(async move {
        cancel_token.cancelled().await;
        cancel_flag.store(true, Ordering::Relaxed);
    });

    let flag_blocking = Arc::clone(&atomic_cancel);
    let res = tokio::task::spawn_blocking(move || {
        compress_to_zip_sync(job_id, &sources, &dest_zip, &flag_blocking, &on_progress)
    })
    .await;

    cancel_watcher.abort();

    match res {
        Ok(r) => r,
        Err(e) => Err(OpsError::Os {
            code: 0,
            message: e.to_string(),
        }),
    }
}

fn compress_to_zip_sync<F>(
    job_id: u64,
    sources: &[VfsPath],
    dest_zip: &VfsPath,
    cancel: &AtomicBool,
    on_progress: &F,
) -> Result<Created, OpsError>
where
    F: Fn(TransferProgress),
{
    let Some(parent) = dest_zip.parent() else {
        return Err(OpsError::InvalidPath(dest_zip.as_canonical_string()));
    };
    let final_zip = resolve_conflict_path(&parent, dest_zip.file_name(), ConflictPolicy::KeepBoth)
        .ok_or_else(|| OpsError::InvalidPath(dest_zip.as_canonical_string()))?;

    for src in sources {
        receipt::check_destination(src, &parent)?;
    }
    let stage = parent.join(&format!(".foliotrail-part-{}", uuid::Uuid::new_v4()));
    let file =
        std::fs::File::create_new(stage.to_platform_display(false)).map_err(|e| OpsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
    let mut writer = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    let title = format!("Compressing {}", final_zip.file_name());
    let start = Instant::now();
    let mut bytes_done = 0u64;
    let mut guard = CycleGuard::new();
    let total = sources.len().max(1);

    for (idx, src) in sources.iter().enumerate() {
        let base_name = src.file_name().to_owned();
        zip_entry_recursive(
            &mut writer,
            opts,
            src,
            &base_name,
            &mut guard,
            cancel,
            &mut |chunk, name| {
                bytes_done = bytes_done.saturating_add(chunk);
                let bps = (bytes_done as f64 / start.elapsed().as_secs_f64().max(0.01)) as u64;
                on_progress(TransferProgress {
                    job_id,
                    title: title.clone(),
                    subtitle: name.to_owned(),
                    progress: ((idx as f32 + 0.5) / total as f32).clamp(0.05, 0.98),
                    bytes_per_sec: bps,
                    finished: false,
                });
            },
        )?;
    }

    writer.finish().map_err(|e| OpsError::Os {
        code: 0,
        message: format!("ZIP finalize failed: {e}"),
    })?;

    on_progress(TransferProgress {
        job_id,
        title,
        subtitle: "Complete".to_owned(),
        progress: 1.0,
        bytes_per_sec: 0,
        finished: true,
    });
    Created::file(stage)?.publish(final_zip)
}

fn zip_entry_recursive<W: std::io::Write + std::io::Seek, F>(
    writer: &mut zip::ZipWriter<W>,
    opts: zip::write::SimpleFileOptions,
    src: &VfsPath,
    rel_name: &str,
    guard: &mut CycleGuard,
    cancel: &AtomicBool,
    on_chunk: &mut F,
) -> Result<(), OpsError>
where
    F: FnMut(u64, &str),
{
    use std::io::{Read, Write};

    if cancel.load(Ordering::Relaxed) {
        return Err(OpsError::Cancelled);
    }

    receipt::check_path(src)?;
    if is_dir_platform(src) {
        let fid = query_file_id_platform(src).unwrap_or(FileId::INVALID);
        guard.enter(src, fid)?;
        let dir_name = format!("{}/", rel_name.trim_end_matches('/'));
        writer
            .add_directory(&dir_name, opts)
            .map_err(|e| OpsError::Os {
                code: 0,
                message: e.to_string(),
            })?;
        let snap = enumerate_dir_platform(src, cancel)?;
        for i in 0..snap.len() {
            if let Ok(idx) = u32::try_from(i) {
                let child = snap.name(idx);
                let child_src = src.join(child);
                let child_rel = format!("{dir_name}{child}");
                zip_entry_recursive(
                    writer, opts, &child_src, &child_rel, guard, cancel, on_chunk,
                )?;
            }
        }
        Ok(())
    } else {
        writer
            .start_file(rel_name, opts)
            .map_err(|e| OpsError::Os {
                code: 0,
                message: e.to_string(),
            })?;
        let mut f =
            std::fs::File::open(src.to_platform_display(false)).map_err(|e| OpsError::Os {
                code: e.raw_os_error().unwrap_or(0) as u32,
                message: e.to_string(),
            })?;
        let mut buf = vec![0u8; 256 * 1024];
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(OpsError::Cancelled);
            }
            let n = f.read(&mut buf).map_err(|e| OpsError::Os {
                code: e.raw_os_error().unwrap_or(0) as u32,
                message: e.to_string(),
            })?;
            if n == 0 {
                break;
            }
            writer.write_all(&buf[..n]).map_err(|e| OpsError::Os {
                code: e.raw_os_error().unwrap_or(0) as u32,
                message: e.to_string(),
            })?;
            on_chunk(n as u64, rel_name);
        }
        Ok(())
    }
}

/// Reads up to 16 KiB of a text/code file safely off the UI thread (zero COM handlers, MotW-safe),
/// supporting both local files and entries inside browsable archives.
pub async fn read_text_preview(path: VfsPath) -> Option<String> {
    tokio::task::spawn_blocking(move || {
        let bytes = if path.is_archive() {
            core_vfs::read_archive_entry_head_sync(&path, 16_384).ok()?
        } else {
            read_head_platform(&path, 16_384).ok()?
        };
        if bytes.is_empty() || bytes.contains(&0) {
            return None;
        }
        let text = String::from_utf8_lossy(&bytes).into_owned();
        Some(text)
    })
    .await
    .ok()
    .flatten()
}

/// Opens the native OS Properties sheet (`Alt+Enter`) off the UI thread.
pub async fn open_properties(path: VfsPath) -> Result<(), OpsError> {
    tokio::task::spawn_blocking(move || open_properties_platform(&path))
        .await
        .map_err(|e| OpsError::Os {
            code: 0,
            message: e.to_string(),
        })?
}

fn copy_entry_recursive<F>(
    src: &VfsPath,
    dst: &VfsPath,
    guard: &mut CycleGuard,
    cancel: &AtomicBool,
    on_chunk: &mut F,
) -> Result<(), OpsError>
where
    F: FnMut(u64),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(OpsError::Cancelled);
    }

    receipt::check_path(src)?;
    if is_dir_platform(src) {
        let fid = query_file_id_platform(src).unwrap_or(FileId::INVALID);
        guard.enter(src, fid)?;
        create_dir_platform(dst)?;

        let snap = enumerate_dir_platform(src, cancel)?;
        for i in 0..snap.len() {
            if let Ok(idx) = u32::try_from(i) {
                let child_name = snap.name(idx);
                let child_src = src.join(child_name);
                let child_dst = dst.join(child_name);
                copy_entry_recursive(&child_src, &child_dst, guard, cancel, on_chunk)?;
            }
        }
        Ok(())
    } else {
        copy_file_platform(src, dst, cancel, on_chunk)?;
        Ok(())
    }
}

fn delete_recursive_platform(path: &VfsPath, guard: &mut CycleGuard) -> Result<(), OpsError> {
    if path.parent().is_none() || path.segments().is_empty() {
        return Err(OpsError::InvalidPath(path.to_string()));
    }
    receipt::check_path(path)?;
    if is_dir_platform(path) {
        let fid = query_file_id_platform(path).unwrap_or(FileId::INVALID);
        guard.enter(path, fid)?;
        let no_cancel = AtomicBool::new(false);
        let snap = enumerate_dir_platform(path, &no_cancel)?;
        for i in 0..snap.len() {
            if let Ok(idx) = u32::try_from(i) {
                let child = path.join(snap.name(idx));
                delete_recursive_platform(&child, guard)?;
            }
        }
    }
    delete_single_platform(path)
}

#[cfg(windows)]
fn map_win_err(path: &VfsPath, err: os_win::WinOsError) -> OpsError {
    match err {
        os_win::WinOsError::Cancelled => OpsError::Cancelled,
        os_win::WinOsError::InvalidPath(p) => OpsError::InvalidPath(p),
        os_win::WinOsError::SharingViolation { processes, .. } => {
            let mapped: Vec<LockingProcess> = processes
                .into_iter()
                .map(|p| LockingProcess {
                    pid: p.pid,
                    app_name: p.app_name,
                    service_name: p.service_name,
                })
                .collect();
            let summary = if mapped.is_empty() {
                "another process".to_owned()
            } else {
                mapped
                    .iter()
                    .map(|p| format!("{} (PID {})", p.app_name, p.pid))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            OpsError::FileLocked {
                path: path.clone(),
                summary,
                locking_processes: mapped,
            }
        }
        os_win::WinOsError::Win32 {
            context,
            win32_code,
            message,
        } => OpsError::Os {
            code: win32_code,
            message: format!("{context}: {message}"),
        },
    }
}

#[cfg(windows)]
fn path_exists(p: &VfsPath) -> bool {
    os_win::path_exists_sync(p)
}

#[cfg(windows)]
fn is_dir_platform(p: &VfsPath) -> bool {
    os_win::is_dir_sync(p)
}

#[cfg(windows)]
fn create_dir_platform(p: &VfsPath) -> Result<(), OpsError> {
    os_win::create_dir_sync(p).map_err(|e| map_win_err(p, e))
}

#[cfg(windows)]
fn move_platform(from: &VfsPath, to: &VfsPath) -> Result<(), OpsError> {
    os_win::move_path_sync(from, to).map_err(|e| map_win_err(from, e))
}

#[cfg(windows)]
fn copy_file_platform<F>(
    src: &VfsPath,
    dst: &VfsPath,
    cancel: &AtomicBool,
    on_chunk: &mut F,
) -> Result<u64, OpsError>
where
    F: FnMut(u64),
{
    os_win::copy_file_chunked_sync(src, dst, cancel, on_chunk).map_err(|e| map_win_err(src, e))
}

#[cfg(windows)]
fn trash_platform(p: &VfsPath) -> Result<(), OpsError> {
    os_win::trash_path_sync(p).map_err(|e| map_win_err(p, e))
}

#[cfg(windows)]
fn delete_single_platform(p: &VfsPath) -> Result<(), OpsError> {
    os_win::delete_permanent_sync(p).map_err(|e| map_win_err(p, e))
}

#[cfg(windows)]
fn query_file_id_platform(p: &VfsPath) -> Result<FileId, OpsError> {
    os_win::query_file_id_sync(p).map_err(|e| map_win_err(p, e))
}

#[cfg(windows)]
fn enumerate_dir_platform(
    p: &VfsPath,
    cancel: &AtomicBool,
) -> Result<core_model::DirectorySnapshot, OpsError> {
    os_win::enumerate_directory_sync(p, cancel).map_err(|e| map_win_err(p, e))
}

#[cfg(windows)]
fn read_head_platform(p: &VfsPath, max_bytes: usize) -> Result<Vec<u8>, OpsError> {
    os_win::read_file_head_sync(p, max_bytes).map_err(|e| map_win_err(p, e))
}

#[cfg(windows)]
fn open_properties_platform(p: &VfsPath) -> Result<(), OpsError> {
    os_win::open_properties_dialog(p).map_err(|e| map_win_err(p, e))
}

#[cfg(not(windows))]
fn path_exists(p: &VfsPath) -> bool {
    std::path::Path::new(&p.to_platform_display(false)).exists()
}

#[cfg(not(windows))]
fn is_dir_platform(p: &VfsPath) -> bool {
    std::path::Path::new(&p.to_platform_display(false)).is_dir()
}

#[cfg(not(windows))]
fn create_dir_platform(p: &VfsPath) -> Result<(), OpsError> {
    std::fs::create_dir(p.to_platform_display(false)).map_err(|e| OpsError::Os {
        code: e.raw_os_error().unwrap_or(0) as u32,
        message: e.to_string(),
    })
}

#[cfg(not(windows))]
fn move_platform(from: &VfsPath, to: &VfsPath) -> Result<(), OpsError> {
    receipt::rename_exclusive(from, to)
}

#[cfg(not(windows))]
fn copy_file_platform<F>(
    src: &VfsPath,
    dst: &VfsPath,
    cancel: &AtomicBool,
    on_chunk: &mut F,
) -> Result<u64, OpsError>
where
    F: FnMut(u64),
{
    use std::io::{Read, Write};
    let mut reader =
        std::fs::File::open(src.to_platform_display(false)).map_err(|e| OpsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
    let mut writer = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dst.to_platform_display(false))
        .map_err(|e| OpsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut total = 0u64;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(OpsError::Cancelled);
        }
        let n = reader.read(&mut buf).map_err(|e| OpsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
        if n == 0 {
            break;
        }
        writer.write_all(&buf[..n]).map_err(|e| OpsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
        total += n as u64;
        on_chunk(n as u64);
    }
    Ok(total)
}

#[cfg(not(windows))]
fn trash_platform(p: &VfsPath) -> Result<(), OpsError> {
    let home = std::env::var("HOME").map_err(|_| OpsError::Os {
        code: 0,
        message: "HOME not set; refusing permanent delete fallback".to_owned(),
    })?;
    let trash_dir = VfsPath::from_raw(&format!("{home}/.Trash"));
    let target = resolve_conflict_path(&trash_dir, p.file_name(), ConflictPolicy::KeepBoth)
        .ok_or_else(|| OpsError::InvalidPath(p.as_canonical_string()))?;
    match move_platform(p, &target) {
        Ok(()) => Ok(()),
        #[cfg(target_os = "macos")]
        Err(_) => {
            let escaped = p
                .to_platform_display(false)
                .replace('\\', "\\\\")
                .replace('"', "\\\"");
            let script = format!(
                "tell application \"Finder\" to delete (POSIX file \"{escaped}\" as alias)"
            );
            let out = std::process::Command::new("osascript")
                .args(["-e", &script])
                .output()
                .map_err(|e| OpsError::Os {
                    code: e.raw_os_error().unwrap_or(0) as u32,
                    message: e.to_string(),
                })?;
            if out.status.success() {
                Ok(())
            } else {
                Err(OpsError::Os {
                    code: 1,
                    message: String::from_utf8_lossy(&out.stderr).trim().to_owned(),
                })
            }
        }
        #[cfg(not(target_os = "macos"))]
        Err(err) => Err(err),
    }
}

#[cfg(not(windows))]
fn delete_single_platform(p: &VfsPath) -> Result<(), OpsError> {
    let os = p.to_platform_display(false);
    let res = if std::path::Path::new(&os).is_dir() {
        std::fs::remove_dir(&os)
    } else {
        std::fs::remove_file(&os)
    };
    res.map_err(|e| OpsError::Os {
        code: e.raw_os_error().unwrap_or(0) as u32,
        message: e.to_string(),
    })
}

#[cfg(unix)]
fn query_file_id_platform(p: &VfsPath) -> Result<FileId, OpsError> {
    use std::os::unix::fs::MetadataExt;
    let meta =
        std::fs::symlink_metadata(p.to_platform_display(false)).map_err(|e| OpsError::Os {
            code: e.raw_os_error().unwrap_or(0) as u32,
            message: e.to_string(),
        })?;
    Ok(FileId::new(meta.dev(), u128::from(meta.ino())))
}

#[cfg(all(not(windows), not(unix)))]
fn query_file_id_platform(_p: &VfsPath) -> Result<FileId, OpsError> {
    Ok(FileId::INVALID)
}

#[cfg(not(windows))]
fn enumerate_dir_platform(
    p: &VfsPath,
    cancel: &AtomicBool,
) -> Result<core_model::DirectorySnapshot, OpsError> {
    use core_model::{
        CloudStatus, DirectorySnapshotBuilder, EntryFlags, EntryKind, SnapshotEntryInput,
    };

    let os_path = p.to_platform_display(false);
    let rd = std::fs::read_dir(&os_path).map_err(|e| OpsError::Os {
        code: e.raw_os_error().unwrap_or(0) as u32,
        message: e.to_string(),
    })?;
    let mut b = DirectorySnapshotBuilder::with_capacity(p.clone(), 64);
    for entry in rd {
        if cancel.load(Ordering::Relaxed) {
            return Err(OpsError::Cancelled);
        }
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        let kind = if meta.file_type().is_symlink() {
            EntryKind::Symlink
        } else if meta.is_dir() {
            EntryKind::Directory
        } else {
            EntryKind::File
        };
        b.push(SnapshotEntryInput {
            name: &name,
            file_id: FileId::INVALID,
            kind,
            size: meta.len(),
            modified_ns: 0,
            created_ns: 0,
            flags: EntryFlags::empty(),
            cloud_status: CloudStatus::Local,
        });
    }
    Ok(b.build())
}

#[cfg(not(windows))]
fn read_head_platform(p: &VfsPath, max_bytes: usize) -> Result<Vec<u8>, OpsError> {
    use std::io::Read;
    let mut f = std::fs::File::open(p.to_platform_display(false)).map_err(|e| OpsError::Os {
        code: e.raw_os_error().unwrap_or(0) as u32,
        message: e.to_string(),
    })?;
    let mut buf = vec![0u8; max_bytes];
    let n = f.read(&mut buf).map_err(|e| OpsError::Os {
        code: e.raw_os_error().unwrap_or(0) as u32,
        message: e.to_string(),
    })?;
    buf.truncate(n);
    Ok(buf)
}

#[cfg(not(windows))]
fn open_properties_platform(p: &VfsPath) -> Result<(), OpsError> {
    #[cfg(target_os = "macos")]
    {
        let escaped = p.to_platform_display(false).replace('"', "\\\"");
        let script = format!(
            "tell application \"Finder\" to open information window of (POSIX file \"{escaped}\" as alias)\ntell application \"Finder\" to activate"
        );
        std::process::Command::new("osascript")
            .args(["-e", &script])
            .spawn()
            .map(|_| ())
            .map_err(|e| OpsError::Os {
                code: e.raw_os_error().unwrap_or(0) as u32,
                message: e.to_string(),
            })
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = p;
        Ok(())
    }
}

/// Run in a blocking worker, before acquiring the journal reservation.
pub fn batch_conflicts(sources: &[VfsPath], dest: &VfsPath) -> bool {
    let mut names = std::collections::HashSet::new();
    sources.iter().any(|s| {
        !names.insert(s.file_name().to_lowercase()) || path_exists(&dest.join(s.file_name()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn batch_rename_handles_swaps_and_wal_undo_redo() -> Result<(), Box<dyn std::error::Error>>
    {
        let tmp = tempfile::tempdir()?;
        let a = tmp.path().join("a.txt");
        let b = tmp.path().join("b.txt");
        std::fs::write(&a, b"alpha")?;
        std::thread::sleep(std::time::Duration::from_millis(35));
        std::fs::write(&b, b"beta")?;

        let va = VfsPath::from_raw(&a.to_string_lossy());
        let vb = VfsPath::from_raw(&b.to_string_lossy());

        // Swap a.txt <-> b.txt (would collide in naive rename!)
        let committed =
            batch_rename_items(vec![(va.clone(), vb.clone()), (vb.clone(), va.clone())]).await?;
        assert_eq!(committed.len(), 2);
        assert_eq!(std::fs::read(&a)?, b"beta");
        assert_eq!(std::fs::read(&b)?, b"alpha");

        // WAL undo restores exact contents
        let mut wal = UndoJournal::new();
        wal.record(WalEntry::BatchRename { pairs: committed });
        let undo_entry = wal.pop_undo()?;
        let _ = execute_wal_undo(undo_entry).await?;
        assert_eq!(std::fs::read(&a)?, b"alpha");
        assert_eq!(std::fs::read(&b)?, b"beta");

        // WAL redo re-applies swap
        let redo_entry = wal.pop_redo()?;
        let _ = execute_wal_redo(redo_entry).await?;
        assert_eq!(std::fs::read(&a)?, b"beta");
        assert_eq!(std::fs::read(&b)?, b"alpha");
        Ok(())
    }

    #[tokio::test]
    async fn extraction_refuses_overwrite() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let src = temp.path().join("note");
        std::fs::write(&src, b"old")?;
        let v = |p: &std::path::Path| VfsPath::from_raw(&p.to_string_lossy());
        let archive = compress_to_zip(
            1,
            vec![v(&src)],
            v(&temp.path().join("note.zip")),
            CancellationToken::new(),
            |_| {},
        )
        .await?;
        std::fs::write(&src, b"new")?;
        let result = extract_archive(
            2,
            archive.path().clone(),
            v(temp.path()),
            CancellationToken::new(),
            |_| {},
        )
        .await;
        assert_eq!(std::fs::read(src)?, b"new");
        assert!(result.is_err());
        Ok(())
    }

    #[test]
    fn extraction_refuses_absolute_and_device_names() {
        for name in [
            "/absolute",
            "dir/CON.txt",
            "sub/.. /escape",
            "a:b",
            "dir/NUL",
            "../escape",
        ] {
            assert!(super::sanitize_relative_path(name).is_err(), "{name}");
        }
    }

    #[tokio::test]
    async fn compress_and_extract_zip_round_trip() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let src_dir = tmp.path().join("project");
        std::fs::create_dir(&src_dir)?;
        std::fs::write(src_dir.join("hello.txt"), b"hello foliotrait")?;

        let zip_out = VfsPath::from_raw(&tmp.path().join("project.zip").to_string_lossy());
        let created = compress_to_zip(
            1,
            vec![VfsPath::from_raw(&src_dir.to_string_lossy())],
            zip_out,
            CancellationToken::new(),
            |_| {},
        )
        .await?;
        assert!(std::path::Path::new(&created.to_platform_display(false)).exists());

        let extract_dir = VfsPath::from_raw(&tmp.path().join("extracted").to_string_lossy());
        let _ = extract_archive(
            2,
            created.path().clone(),
            extract_dir,
            CancellationToken::new(),
            |_| {},
        )
        .await?;
        assert_eq!(
            std::fs::read(tmp.path().join("extracted/project/hello.txt"))?,
            b"hello foliotrait"
        );
        Ok(())
    }
}
