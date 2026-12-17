#![forbid(unsafe_code)]

//! Dual-mode instant search (Everything IPC + built-in cancellable scanner) and async
//! directory size aggregation (`AGENTS.md` §4.2, `SRCH-01`, `VIEW-03`).
//!
//! Hard invariants:
//! - `#![forbid(unsafe_code)]`
//! - Never blocks directory listing or the UI thread.
//! - Uses `CycleGuard` `(VolumeSerialNumber, FileId)` during recursive folder size aggregation
//!   so NTFS junctions and circular symlinks never cause infinite loops.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use core_model::{EntryKind, FileId, VfsPath};
use core_ops::CycleGuard;
use thiserror::Error;
use tokio_util::sync::CancellationToken;

pub mod git;

pub use git::{inspect_git_repo_async, GitFileStatus, GitRepoStatus};

#[derive(Debug, Error)]
pub enum IndexError {
    #[error("search backend unavailable: {0}")]
    BackendUnavailable(String),
    #[error("search cancelled")]
    Cancelled,
}

/// Active search engine mode surfaced in the `Ctrl+K` / `Cmd+K` Command Palette badge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchBackendKind {
    EverythingIpc,
    Spotlight,
    BuiltInFastScan,
}

impl SearchBackendKind {
    pub const fn label(self) -> &'static str {
        match self {
            Self::EverythingIpc => "Everything IPC",
            Self::Spotlight => "Spotlight",
            Self::BuiltInFastScan => "Fast Index",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchQuery {
    pub root: Option<VfsPath>,
    pub pattern: String,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub path: VfsPath,
    pub is_dir: bool,
    pub size: u64,
    pub score: u32,
}

#[derive(Debug, Clone)]
pub struct SearchResponse {
    pub backend: SearchBackendKind,
    pub hits: Vec<SearchHit>,
}

/// Runs a cancellable dual-mode search:
/// 1. Tries Everything IPC if available (zero duplicate memory).
/// 2. Seamlessly falls back to a bounded, cancellable breadth-first scanner rooted at `query.root`.
pub async fn search_async(
    query: SearchQuery,
    cancel: CancellationToken,
) -> Result<SearchResponse, IndexError> {
    if cancel.is_cancelled() {
        return Err(IndexError::Cancelled);
    }
    let trimmed = query.pattern.trim().to_owned();
    if trimmed.is_empty() {
        return Ok(SearchResponse {
            backend: detect_preferred_backend(),
            hits: Vec::new(),
        });
    }

    let atomic_cancel = Arc::new(AtomicBool::new(false));
    let cancel_flag = Arc::clone(&atomic_cancel);
    let cancel_token = cancel.clone();
    let cancel_watch = tokio::spawn(async move {
        cancel_token.cancelled().await;
        cancel_flag.store(true, Ordering::Relaxed);
    });

    let flag_blocking = Arc::clone(&atomic_cancel);
    let join_res = tokio::task::spawn_blocking(move || {
        let limit = query.limit.clamp(1, 200);

        // 1. Everything IPC fast path (Windows)
        #[cfg(windows)]
        if let Some(paths) = os_win::query_everything_cli(&trimmed, query.root.as_ref(), limit) {
            let mut hits: Vec<SearchHit> = paths
                .into_iter()
                .map(|path| {
                    let is_dir = os_win::is_dir_sync(&path);
                    let score = score_match(path.file_name(), &trimmed);
                    SearchHit {
                        path,
                        is_dir,
                        size: 0,
                        score,
                    }
                })
                .collect();
            hits.sort_by_key(|a| std::cmp::Reverse(a.score));
            return Ok(SearchResponse {
                backend: SearchBackendKind::EverythingIpc,
                hits,
            });
        }

        // 1b. macOS Hybrid Search: fast local BFS in current directory + Spotlight (`mdfind`)
        #[cfg(target_os = "macos")]
        {
            let mut merged: Vec<SearchHit> = Vec::new();
            let mut seen = std::collections::HashSet::new();

            if let Some(root) = query
                .root
                .as_ref()
                .filter(|p| !p.is_virtual() && !p.is_archive())
            {
                if let Ok(local_hits) = scan_bfs_sync(root, &trimmed, limit, 5_000, &flag_blocking)
                {
                    for hit in local_hits {
                        if seen.insert(hit.path.as_canonical_string()) {
                            merged.push(hit);
                        }
                    }
                }
            }

            if !flag_blocking.load(Ordering::Relaxed) {
                if let Some(spot_hits) = query_macos_spotlight(&trimmed, query.root.as_ref(), limit)
                {
                    for hit in spot_hits {
                        if seen.insert(hit.path.as_canonical_string()) {
                            merged.push(hit);
                        }
                    }
                }
            }

            if !merged.is_empty() {
                merged.sort_by(|a, b| {
                    b.score
                        .cmp(&a.score)
                        .then_with(|| a.path.file_name().cmp(b.path.file_name()))
                });
                merged.truncate(limit);
                return Ok(SearchResponse {
                    backend: SearchBackendKind::Spotlight,
                    hits: merged,
                });
            }
        }

        // 2. Built-in cancellable breadth-first fast scan fallback
        let Some(root) = query.root.filter(|p| !p.is_virtual()) else {
            return Ok(SearchResponse {
                backend: SearchBackendKind::BuiltInFastScan,
                hits: Vec::new(),
            });
        };
        let hits = scan_bfs_sync(&root, &trimmed, limit, usize::MAX, &flag_blocking)?;
        Ok(SearchResponse {
            backend: SearchBackendKind::BuiltInFastScan,
            hits,
        })
    })
    .await;

    cancel_watch.abort();

    match join_res {
        Ok(res) => res,
        Err(err) => Err(IndexError::BackendUnavailable(err.to_string())),
    }
}

/// Computes real recursive folder sizes asynchronously (`VIEW-03`) without blocking directory listing.
///
/// Calls `on_size(folder_name, total_bytes)` for each child folder as soon as it finishes,
/// respecting `cancel` and guarding against circular junctions/symlinks via `CycleGuard`.
pub async fn aggregate_folder_sizes_async<F>(
    parent: VfsPath,
    folder_names: Vec<String>,
    cancel: CancellationToken,
    on_size: F,
) where
    F: Fn(String, u64) + Send + Sync + 'static,
{
    if parent.is_virtual() || folder_names.is_empty() {
        return;
    }

    let atomic_cancel = Arc::new(AtomicBool::new(false));
    let cancel_flag = Arc::clone(&atomic_cancel);
    let cancel_token = cancel.clone();
    let cancel_watch = tokio::spawn(async move {
        cancel_token.cancelled().await;
        cancel_flag.store(true, Ordering::Relaxed);
    });

    let flag_blocking = Arc::clone(&atomic_cancel);
    let _ = tokio::task::spawn_blocking(move || {
        for name in folder_names {
            if flag_blocking.load(Ordering::Relaxed) {
                break;
            }
            let dir_path = parent.join(&name);
            if let Some(total) = compute_single_folder_size(&dir_path, 50_000, &flag_blocking) {
                on_size(name, total);
            }
        }
    })
    .await;

    cancel_watch.abort();
}

/// Returns the detected search backend for display before the first query completes.
pub fn detect_preferred_backend() -> SearchBackendKind {
    #[cfg(windows)]
    if os_win::is_everything_running() {
        return SearchBackendKind::EverythingIpc;
    }
    #[cfg(target_os = "macos")]
    {
        SearchBackendKind::Spotlight
    }
    #[cfg(not(target_os = "macos"))]
    SearchBackendKind::BuiltInFastScan
}

fn scan_bfs_sync(
    root: &VfsPath,
    pattern: &str,
    limit: usize,
    max_entries_visited: usize,
    cancel: &AtomicBool,
) -> Result<Vec<SearchHit>, IndexError> {
    let pattern_lower = pattern.to_lowercase();
    let mut queue = VecDeque::new();
    queue.push_back((root.clone(), 0u32));

    let mut guard = CycleGuard::new();
    let mut hits = Vec::new();
    let mut visited = 0usize;

    while let Some((dir, depth)) = queue.pop_front() {
        if cancel.load(Ordering::Relaxed) {
            return Err(IndexError::Cancelled);
        }
        if visited >= max_entries_visited {
            break;
        }
        let fid = query_file_id_platform(&dir);
        if guard.enter(&dir, fid).is_err() {
            continue;
        }
        let Ok(snap) = enumerate_dir_platform(&dir, cancel) else {
            continue;
        };

        for i in 0..snap.len() {
            if cancel.load(Ordering::Relaxed) {
                return Err(IndexError::Cancelled);
            }
            if visited >= max_entries_visited {
                break;
            }
            visited += 1;
            let Ok(idx) = u32::try_from(i) else {
                continue;
            };
            let name = snap.name(idx);
            let name_lower = snap.name_lower(idx);
            let kind = snap.kind(idx);
            let full = || dir.join(name);

            if let Some(base_score) = fuzzy_score(name_lower, &pattern_lower) {
                let score = base_score.saturating_sub(depth * 10);
                hits.push(SearchHit {
                    path: full(),
                    is_dir: kind.is_dir_like(),
                    size: snap.size(idx),
                    score,
                });
                if hits.len() > limit.saturating_mul(2) {
                    hits.sort_by(rank);
                    hits.truncate(limit);
                }
            }

            if kind == EntryKind::Directory
                && (fid.is_valid() || depth < 64)
                && !snap
                    .flags(idx)
                    .contains(core_model::EntryFlags::REPARSE_POINT)
                && !name.starts_with('.')
            {
                queue.push_back((full(), depth + 1));
            }
        }
    }

    hits.sort_by(rank);
    hits.truncate(limit);
    Ok(hits)
}
fn rank(a: &SearchHit, b: &SearchHit) -> std::cmp::Ordering {
    b.score
        .cmp(&a.score)
        .then_with(|| a.path.file_name().cmp(b.path.file_name()))
}

fn compute_single_folder_size(
    dir: &VfsPath,
    max_entries: usize,
    cancel: &AtomicBool,
) -> Option<u64> {
    let mut queue = VecDeque::new();
    queue.push_back(dir.clone());

    let mut guard = CycleGuard::new();
    let mut total_bytes: u64 = 0;
    let mut visited = 0usize;

    while let Some(current) = queue.pop_front() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let fid = query_file_id_platform(&current);
        if !fid.is_valid() || guard.enter(&current, fid).is_err() {
            return None;
        }
        let snap = enumerate_dir_platform(&current, cancel).ok()?;
        for i in 0..snap.len() {
            visited += 1;
            if visited > max_entries {
                return None;
            }
            let Ok(idx) = u32::try_from(i) else {
                continue;
            };
            if snap
                .flags(idx)
                .contains(core_model::EntryFlags::REPARSE_POINT)
            {
                continue;
            }
            match snap.kind(idx) {
                EntryKind::Directory => {
                    queue.push_back(current.join(snap.name(idx)));
                }
                EntryKind::File => {
                    total_bytes = total_bytes.saturating_add(snap.size(idx));
                }
                // Never follow symlinks/junctions during folder size aggregation!
                _ => {}
            }
        }
    }
    Some(total_bytes)
}

/// Scores filename relevance: exact > prefix > substring > fuzzy subsequence.
pub fn score_match(name: &str, query: &str) -> u32 {
    let nl = name.to_lowercase();
    let ql = query.to_lowercase();
    fuzzy_score(&nl, &ql).unwrap_or(100)
}

/// Returns `Some(score)` when `query_lower` matches `name_lower` (exact, prefix, substring, or fuzzy subsequence).
pub fn fuzzy_score(name_lower: &str, query_lower: &str) -> Option<u32> {
    if query_lower.is_empty() {
        return Some(100);
    }
    if name_lower == query_lower {
        return Some(1000);
    }
    if name_lower.starts_with(query_lower) {
        return Some(750);
    }
    if name_lower.contains(query_lower) {
        return Some(500);
    }
    // Fuzzy subsequence check (e.g. "mwc" matches "mainwindowcontroller.swift")
    let mut q_chars = query_lower.chars();
    let mut current = q_chars.next()?;
    let mut consecutive = 0u32;
    let mut bonus = 0u32;
    let mut prev_matched = false;
    for ch in name_lower.chars() {
        if ch == current {
            if prev_matched {
                consecutive = consecutive.saturating_add(1);
                bonus = bonus.saturating_add(15 * consecutive.min(4));
            }
            prev_matched = true;
            if let Some(next) = q_chars.next() {
                current = next;
            } else {
                return Some(220u32.saturating_add(bonus).min(450));
            }
        } else {
            prev_matched = false;
            consecutive = 0;
        }
    }
    None
}

#[cfg(windows)]
fn query_file_id_platform(path: &VfsPath) -> FileId {
    os_win::query_file_id_sync(path).unwrap_or(FileId::INVALID)
}

#[cfg(windows)]
fn enumerate_dir_platform(
    path: &VfsPath,
    cancel: &AtomicBool,
) -> Result<core_model::DirectorySnapshot, IndexError> {
    os_win::enumerate_directory_sync(path, cancel).map_err(|e| match e {
        os_win::WinOsError::Cancelled => IndexError::Cancelled,
        other => IndexError::BackendUnavailable(other.to_string()),
    })
}

#[cfg(target_os = "macos")]
fn query_macos_spotlight(
    pattern: &str,
    root: Option<&VfsPath>,
    limit: usize,
) -> Option<Vec<SearchHit>> {
    let mut cmd = std::process::Command::new("mdfind");
    if let Some(dir) = root {
        if !dir.is_virtual() {
            cmd.args(["-onlyin", &dir.to_platform_display(false)]);
        }
    }
    cmd.args(["-name", pattern]);
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut hits: Vec<SearchHit> = stdout
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(limit)
        .map(|line| {
            let meta = std::fs::symlink_metadata(line).ok();
            let is_dir = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
            let size = meta.as_ref().map_or(0, std::fs::Metadata::len);
            let path = VfsPath::from_raw(line);
            let score = score_match(path.file_name(), pattern);
            SearchHit {
                path,
                is_dir,
                size,
                score,
            }
        })
        .collect();
    hits.sort_by_key(|a| std::cmp::Reverse(a.score));
    Some(hits)
}

#[cfg(unix)]
fn query_file_id_platform(path: &VfsPath) -> FileId {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(path.to_platform_display(false))
        .map(|m| FileId::new(m.dev(), u128::from(m.ino())))
        .unwrap_or(FileId::INVALID)
}

#[cfg(all(not(windows), not(unix)))]
fn query_file_id_platform(_path: &VfsPath) -> FileId {
    FileId::INVALID
}

#[cfg(not(windows))]
fn enumerate_dir_platform(
    path: &VfsPath,
    cancel: &AtomicBool,
) -> Result<core_model::DirectorySnapshot, IndexError> {
    use core_model::{CloudStatus, DirectorySnapshotBuilder, EntryFlags, SnapshotEntryInput};

    let os_path = path.to_platform_display(false);
    let rd =
        std::fs::read_dir(&os_path).map_err(|e| IndexError::BackendUnavailable(e.to_string()))?;
    let mut builder = DirectorySnapshotBuilder::with_capacity(path.clone(), 64);
    for entry in rd {
        if cancel.load(Ordering::Relaxed) {
            return Err(IndexError::Cancelled);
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
        builder.push(SnapshotEntryInput {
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
    Ok(builder.build())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_budget_and_incomplete_size() -> Result<(), Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let dir = VfsPath::from_raw(&temp.path().to_string_lossy());
        std::fs::write(temp.path().join("needle"), b"one")?;
        let flag = AtomicBool::new(false);
        assert_eq!(scan_bfs_sync(&dir, "needle", 1, 1, &flag)?.len(), 1);
        assert_eq!(compute_single_folder_size(&dir, 0, &flag), None);
        let mut child = temp.path().to_owned();
        for _ in 0..12 {
            child.push("deep");
            std::fs::create_dir(&child)?;
        }
        std::fs::write(child.join("deep-record"), b"abc")?;
        assert_eq!(scan_bfs_sync(&dir, "deep-record", 1, 100, &flag)?.len(), 1);
        flag.store(true, Ordering::Relaxed);
        assert!(matches!(
            scan_bfs_sync(&dir, "deep-record", 1, 100, &flag),
            Err(IndexError::Cancelled)
        ));
        Ok(())
    }

    #[test]
    fn relevance_scoring_ranks_exact_over_prefix_over_substring() {
        assert!(score_match("main.rs", "main.rs") > score_match("main_window.rs", "main"));
        assert!(score_match("main_window.rs", "main") > score_match("app_main.rs", "main"));
    }
}
