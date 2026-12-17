//! Non-blocking, cancellable Git repository status inspector (`#![forbid(unsafe_code)]`).
//!
//! Designed to beat RustyFiles/Arke on developer workflows:
//! - Zero process spawns outside Git repositories (fast `.git` ancestor walk <0.1ms).
//! - Runs strictly off the UI thread with cooperative cancellation.
//! - Propagates dirty status upward onto child directories so folders containing modified
//!   files immediately display crisp status badges.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use core_model::VfsPath;
use tokio_util::sync::CancellationToken;

/// Per-entry Git working tree / index status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GitFileStatus {
    Conflict,
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
    Ignored,
}

impl GitFileStatus {
    /// Short single-letter badge shown in the file list (`M`, `A`, `U`, `D`, `R`, `!`, `I`).
    pub const fn badge(self) -> &'static str {
        match self {
            Self::Conflict => "!",
            Self::Modified => "M",
            Self::Added => "A",
            Self::Deleted => "D",
            Self::Renamed => "R",
            Self::Untracked => "U",
            Self::Ignored => "I",
        }
    }

    /// Lowercase wire code for FFI / UI rendering.
    pub const fn wire_code(self) -> &'static str {
        match self {
            Self::Conflict => "conflict",
            Self::Modified => "modified",
            Self::Added => "added",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
            Self::Untracked => "untracked",
            Self::Ignored => "ignored",
        }
    }

    const fn severity(self) -> u8 {
        match self {
            Self::Conflict => 7,
            Self::Modified => 6,
            Self::Added => 5,
            Self::Deleted => 4,
            Self::Renamed => 3,
            Self::Untracked => 2,
            Self::Ignored => 1,
        }
    }

    /// Merges two statuses when propagating child statuses onto a parent folder.
    pub const fn merge(self, other: Self) -> Self {
        if other.severity() > self.severity() {
            other
        } else {
            self
        }
    }
}

/// Snapshot of Git repository metadata and direct-child statuses for a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRepoStatus {
    pub repo_root: VfsPath,
    pub branch: String,
    pub ahead: u32,
    pub behind: u32,
    pub dirty_count: usize,
    /// Map from direct child entry name in the inspected directory to its `GitFileStatus`.
    pub entries: HashMap<String, GitFileStatus>,
}

/// Asynchronously inspects Git repository status for `dir` without blocking the UI thread.
/// Returns `None` immediately when `dir` is virtual, an archive, or not inside a Git repo.
pub async fn inspect_git_repo_async(
    dir: VfsPath,
    cancel: CancellationToken,
) -> Option<GitRepoStatus> {
    if dir.is_virtual() || dir.is_archive() || cancel.is_cancelled() {
        return None;
    }

    let atomic_cancel = Arc::new(AtomicBool::new(false));
    let cancel_flag = Arc::clone(&atomic_cancel);
    let cancel_tok = cancel.clone();
    let watch = tokio::spawn(async move {
        cancel_tok.cancelled().await;
        cancel_flag.store(true, Ordering::Relaxed);
    });

    let flag_blocking = Arc::clone(&atomic_cancel);
    let res = tokio::task::spawn_blocking(move || inspect_git_repo_sync(&dir, &flag_blocking))
        .await
        .ok()
        .flatten();

    watch.abort();
    res
}

fn find_git_root(start: &Path) -> Option<PathBuf> {
    let mut current = Some(start);
    let mut depth = 0usize;
    while let Some(dir) = current {
        if depth > 48 {
            break;
        }
        if dir.join(".git").exists() {
            return Some(dir.to_path_buf());
        }
        current = dir.parent();
        depth += 1;
    }
    None
}

fn inspect_git_repo_sync(dir: &VfsPath, cancel: &AtomicBool) -> Option<GitRepoStatus> {
    let os_dir = dir.to_platform_display(false);
    let dir_path = Path::new(&os_dir);
    let repo_root_fs = find_git_root(dir_path)?;
    if cancel.load(Ordering::Relaxed) {
        return None;
    }

    let rel_prefix = dir_path
        .strip_prefix(&repo_root_fs)
        .ok()
        .map(|p| {
            let s = p.to_string_lossy().replace('\\', "/");
            if s.is_empty() {
                String::new()
            } else {
                format!("{}/", s.trim_matches('/'))
            }
        })
        .unwrap_or_default();

    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(&repo_root_fs)
        .args([
            "-c",
            "core.quotepath=false",
            "status",
            "--porcelain=v1",
            "-b",
            "--untracked-files=normal",
            "--ignored=matching",
        ])
        .output()
        .ok()?;

    if cancel.load(Ordering::Relaxed) || !output.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let repo_root = VfsPath::from_raw(&repo_root_fs.to_string_lossy());
    Some(parse_porcelain_v1(&stdout, repo_root, &rel_prefix))
}

/// Pure parser for `git status --porcelain=v1 -b` output.
pub fn parse_porcelain_v1(stdout: &str, repo_root: VfsPath, rel_prefix: &str) -> GitRepoStatus {
    let mut branch = "HEAD".to_owned();
    let mut ahead = 0u32;
    let mut behind = 0u32;
    let mut dirty_count = 0usize;
    let mut entries: HashMap<String, GitFileStatus> = HashMap::new();

    for line in stdout.lines() {
        if let Some(header) = line.strip_prefix("## ") {
            let (b, a, bh) = parse_branch_header(header);
            branch = b;
            ahead = a;
            behind = bh;
            continue;
        }
        if line.len() < 4 {
            continue;
        }
        let bytes = line.as_bytes();
        let x = bytes[0] as char;
        let y = bytes[1] as char;
        let raw_path = &line[3..];
        let effective_path = if let Some((_, dst)) = raw_path.split_once(" -> ") {
            dst
        } else {
            raw_path
        };
        let clean_path = effective_path
            .trim_matches('"')
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_owned();

        let status = classify_xy(x, y);
        if status != GitFileStatus::Ignored {
            dirty_count = dirty_count.saturating_add(1);
        }

        let remainder = if rel_prefix.is_empty() {
            clean_path.as_str()
        } else if let Some(rest) = clean_path.strip_prefix(rel_prefix) {
            rest
        } else {
            continue;
        };

        if remainder.is_empty() {
            continue;
        }
        let child_name = remainder.split('/').next().unwrap_or_default().to_owned();
        if child_name.is_empty() {
            continue;
        }
        entries
            .entry(child_name)
            .and_modify(|existing| *existing = existing.merge(status))
            .or_insert(status);
    }

    GitRepoStatus {
        repo_root,
        branch,
        ahead,
        behind,
        dirty_count,
        entries,
    }
}

fn classify_xy(x: char, y: char) -> GitFileStatus {
    if matches!((x, y), ('U', _) | (_, 'U') | ('A', 'A') | ('D', 'D')) {
        return GitFileStatus::Conflict;
    }
    if x == '?' && y == '?' {
        return GitFileStatus::Untracked;
    }
    if x == '!' && y == '!' {
        return GitFileStatus::Ignored;
    }
    if x == 'M' || y == 'M' {
        return GitFileStatus::Modified;
    }
    if x == 'A' || y == 'A' {
        return GitFileStatus::Added;
    }
    if x == 'D' || y == 'D' {
        return GitFileStatus::Deleted;
    }
    if x == 'R' || y == 'R' || x == 'C' || y == 'C' {
        return GitFileStatus::Renamed;
    }
    GitFileStatus::Modified
}

fn parse_branch_header(header: &str) -> (String, u32, u32) {
    let trimmed = header.trim();
    if let Some(rest) = trimmed.strip_prefix("No commits yet on ") {
        return (rest.trim().to_owned(), 0, 0);
    }
    if trimmed.starts_with("HEAD (no branch)") {
        return ("HEAD (detached)".to_owned(), 0, 0);
    }

    let mut ahead = 0u32;
    let mut behind = 0u32;
    let main_part = if let Some((left, bracket)) = trimmed.split_once(" [") {
        let info = bracket.trim_end_matches(']');
        for token in info.split(',') {
            let t = token.trim();
            if let Some(n) = t.strip_prefix("ahead ") {
                ahead = n.parse().unwrap_or(0);
            } else if let Some(n) = t.strip_prefix("behind ") {
                behind = n.parse().unwrap_or(0);
            }
        }
        left
    } else {
        trimmed
    };

    let branch = main_part
        .split("...")
        .next()
        .unwrap_or(main_part)
        .trim()
        .to_owned();
    (branch, ahead, behind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_porcelain_branch_ahead_behind_and_propagates_folder_status() {
        let sample = "\
## v2-rust...origin/v2-rust [ahead 2, behind 1]
 M crates/core-vfs/src/lib.rs
?? crates/core-vfs/src/archive.rs
A  README.md
!! target/
";
        let root = VfsPath::from_raw("/Users/dev/foliotrait");
        let top = parse_porcelain_v1(sample, root.clone(), "");
        assert_eq!(top.branch, "v2-rust");
        assert_eq!(top.ahead, 2);
        assert_eq!(top.behind, 1);
        assert_eq!(top.dirty_count, 3);
        // Folder `crates` inherits highest-severity child status (`Modified` > `Untracked`)
        assert_eq!(top.entries.get("crates"), Some(&GitFileStatus::Modified));
        assert_eq!(top.entries.get("README.md"), Some(&GitFileStatus::Added));
        assert_eq!(top.entries.get("target"), Some(&GitFileStatus::Ignored));

        let sub = parse_porcelain_v1(sample, root, "crates/core-vfs/src/");
        assert_eq!(sub.entries.get("lib.rs"), Some(&GitFileStatus::Modified));
        assert_eq!(
            sub.entries.get("archive.rs"),
            Some(&GitFileStatus::Untracked)
        );
        assert!(!sub.entries.contains_key("README.md"));
    }
}
