//! Explicit, conservative Git write operations: stage/unstage files and commit the current
//! index. Every index/ref update uses an exclusive `.lock` file and atomic rename; failures
//! clean up their lock and leave the old index/ref bytes untouched.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::object::{hex_to_oid, tree_entry_kind, GitModeKind, GitObjectKind};
use crate::repo::{is_safe_ref_name, join_git_path, GitIndex, GitLeaf, IndexEntry, Repository};
use crate::sha1::Sha1;
use crate::GitError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitIdentity {
    pub name: String,
    pub email: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStageOutcome {
    pub paths: Vec<String>,
    pub object_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommitOutcome {
    pub commit: String,
    pub tree: String,
    pub reference: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitBranchOutcome {
    pub name: String,
    pub reference: String,
    pub oid: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitSwitchOutcome {
    pub branch: String,
    pub reference: String,
    pub oid: String,
    pub changed_paths: usize,
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct FileLock {
    path: PathBuf,
    committed: bool,
}

impl Drop for FileLock {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_file(&self.path);
        }
    }
}

impl FileLock {
    fn acquire(path: &Path) -> Result<Self, GitError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(file) => {
                file.sync_all()?;
                Ok(Self {
                    path: path.to_path_buf(),
                    committed: false,
                })
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Err(
                GitError::Unsupported(format!("Git lock already exists: {}", path.display())),
            ),
            Err(err) => Err(err.into()),
        }
    }

    fn commit_bytes(mut self, bytes: &[u8], target: &Path) -> Result<(), GitError> {
        {
            let mut file = OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&self.path)?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }
        fs::rename(&self.path, target)?;
        self.committed = true;
        Ok(())
    }
}

#[derive(Debug, Clone)]
enum TreeNode {
    Dir(BTreeMap<String, TreeNode>),
    Leaf { mode: u32, oid: [u8; 20] },
}

impl Repository {
    /// Creates a local branch ref at an existing commit without switching to it. The working
    /// tree and index are untouched; the ref is written through `<ref>.lock` + atomic rename.
    pub fn create_branch(
        &mut self,
        name: &str,
        start_oid: &str,
    ) -> Result<GitBranchOutcome, GitError> {
        validate_branch_name(name)?;
        let commit_oid = self.peel_to_commit(start_oid)?;
        let reference = format!("refs/heads/{name}");
        if self.resolve_ref(&reference, 0)?.is_some() {
            return Err(GitError::Unsupported(format!(
                "branch already exists: {name}"
            )));
        }
        let ref_path = self.common_dir.join(&reference);
        let lock_path = PathBuf::from(format!("{}.lock", ref_path.to_string_lossy()));
        let lock = FileLock::acquire(&lock_path)?;
        if self.resolve_ref(&reference, 0)?.is_some() {
            return Err(GitError::Unsupported(
                "branch was created concurrently; nothing was overwritten".into(),
            ));
        }
        lock.commit_bytes(format!("{commit_oid}\n").as_bytes(), &ref_path)?;
        Ok(GitBranchOutcome {
            name: name.to_owned(),
            reference,
            oid: commit_oid,
        })
    }

    fn begin_index_write(&self) -> Result<(FileLock, GitIndex), GitError> {
        let lock = FileLock::acquire(&self.git_dir.join("index.lock"))?;
        let index = self.read_index()?;
        ensure_index_writable(&index)?;
        Ok((lock, index))
    }

    /// Switches to an existing local branch only from a completely clean working tree/index
    /// (including no untracked files). Regular/executable files are updated with temp-file
    /// renames; old bytes are kept in memory for rollback until index and HEAD are committed.
    /// Symlinks/submodules and dirty states are refused before any mutation.
    pub fn switch_branch(&mut self, name: &str) -> Result<GitSwitchOutcome, GitError> {
        validate_branch_name(name)?;
        let work_tree = self
            .work_tree
            .clone()
            .ok_or_else(|| GitError::Unsupported("bare repository has no working tree".into()))?;
        let head = self.head()?;
        let Some(current_ref) = head.reference.clone() else {
            return Err(GitError::Unsupported(
                "switching from a detached HEAD is not supported yet".into(),
            ));
        };
        if !current_ref.starts_with("refs/heads/") {
            return Err(GitError::Unsupported(
                "only local branch switching is supported yet".into(),
            ));
        }
        let target_ref = format!("refs/heads/{name}");
        if current_ref == target_ref {
            let oid = head.oid.unwrap_or_default();
            return Ok(GitSwitchOutcome {
                branch: name.to_owned(),
                reference: target_ref,
                oid,
                changed_paths: 0,
            });
        }
        let target_oid = self
            .resolve_ref(&target_ref, 0)?
            .ok_or_else(|| GitError::Unsupported(format!("branch does not exist: {name}")))?;
        let target_commit = self.peel_to_commit(&target_oid)?;
        let status = self
            .status()
            .map_err(|err| GitError::Unsupported(format!("pre-switch status failed: {err}")))?;
        if !status.staged.is_empty()
            || !status.unstaged.is_empty()
            || !status.untracked.is_empty()
            || !status.conflicted.is_empty()
        {
            return Err(GitError::Unsupported(
                "working tree or index has staged, unstaged, untracked or conflicted changes; branch switch refused".into(),
            ));
        }
        let old_commit = match &head.oid {
            Some(oid) => self.peel_to_commit(oid)?,
            None => {
                return Err(GitError::Unsupported(
                    "switching from an unborn branch is not supported yet".into(),
                ))
            }
        };
        let old_map = self.commit_tree_map(&old_commit)?;
        let new_map = self.commit_tree_map(&target_commit)?;
        for map in [&old_map, &new_map] {
            for (path, leaf) in map {
                if !matches!(
                    tree_entry_kind(leaf.mode),
                    GitModeKind::Blob | GitModeKind::Executable
                ) {
                    return Err(GitError::Unsupported(format!(
                        "branch switch with symlink or submodule is not supported yet: {path}"
                    )));
                }
            }
        }
        let mut changed_paths = BTreeMap::<String, ()>::new();
        for path in old_map.keys().chain(new_map.keys()) {
            if old_map.get(path) != new_map.get(path) {
                changed_paths.insert(path.clone(), ());
            }
        }
        let mut backups: Vec<(String, u32, Vec<u8>)> = Vec::new();
        let mut new_files: Vec<(String, u32, Vec<u8>)> = Vec::new();
        for path in changed_paths.keys() {
            validate_relative_path(path)?;
            if let Some(leaf) = old_map.get(path) {
                let native = join_git_path(&work_tree, path);
                let bytes = fs::read(&native).map_err(|err| {
                    GitError::Unsupported(format!(
                        "cannot back up changed worktree file {path}: {err}"
                    ))
                })?;
                if git_blob_oid_bytes(&bytes) != leaf.oid {
                    return Err(GitError::Unsupported(format!(
                        "worktree file {path} does not match HEAD; branch switch refused"
                    )));
                }
                backups.push((path.clone(), leaf.mode, bytes));
            }
            if let Some(leaf) = new_map.get(path) {
                let object = self.read_object_for_write(&leaf.oid)?;
                if object.kind != GitObjectKind::Blob {
                    return Err(GitError::Corrupt(format!(
                        "branch tree entry {path} does not reference a blob"
                    )));
                }
                new_files.push((path.clone(), leaf.mode, object.data));
            }
        }
        let new_entries = index_entries_from_tree(&new_map)?;
        let new_index_bytes = serialize_index(&new_entries)?;
        let index_path = self.git_dir.join("index");
        let head_path = self.git_dir.join("HEAD");
        let old_index_bytes = fs::read(&index_path).unwrap_or_default();
        let index_lock = FileLock::acquire(&self.git_dir.join("index.lock"))?;
        let head_lock = FileLock::acquire(&self.git_dir.join("HEAD.lock"))?;
        let current_head = self.head()?;
        if current_head.reference != Some(current_ref.clone())
            || current_head.oid != head.oid
            || self.resolve_ref(&current_ref, 0)? != head.oid
            || self.resolve_ref(&target_ref, 0)? != Some(target_oid.clone())
        {
            return Err(GitError::Unsupported(
                "HEAD or branch ref changed concurrently; nothing was written".into(),
            ));
        }
        let status = self.status()?;
        if !status.staged.is_empty()
            || !status.unstaged.is_empty()
            || !status.untracked.is_empty()
            || !status.conflicted.is_empty()
        {
            return Err(GitError::Unsupported(
                "working tree changed concurrently; branch switch refused".into(),
            ));
        }

        let mutate = (|| -> Result<(), GitError> {
            for (path, _, _) in &backups {
                let native = join_git_path(&work_tree, path);
                match fs::remove_file(&native) {
                    Ok(()) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => return Err(err.into()),
                }
            }
            for (path, _, _) in &backups {
                prune_empty_parents(&work_tree, path);
            }
            for (path, mode, bytes) in &new_files {
                write_worktree_file(&work_tree, path, *mode, bytes)?;
            }
            Ok(())
        })();
        if let Err(err) = mutate {
            let rollback = rollback_checkout(&work_tree, &backups, &new_files);
            let primary = GitError::Unsupported(format!("worktree mutation failed: {err}"));
            return Err(checkout_failure(primary, rollback));
        }
        // Index lock guard stays alive until here; commit index bytes atomically.
        let index_written = index_lock.commit_bytes(&new_index_bytes, &index_path);
        if let Err(err) = index_written {
            let rollback = rollback_checkout(&work_tree, &backups, &new_files);
            let _ = restore_file(
                &self.git_dir.join("index.lock"),
                &index_path,
                &old_index_bytes,
            );
            let primary = GitError::Unsupported(format!("index update failed: {err}"));
            return Err(checkout_failure(primary, rollback));
        }
        let head_result =
            head_lock.commit_bytes(format!("ref: {target_ref}\n").as_bytes(), &head_path);
        if let Err(err) = head_result {
            let _ = restore_file(
                &self.git_dir.join("index.lock"),
                &index_path,
                &old_index_bytes,
            );
            let rollback = rollback_checkout(&work_tree, &backups, &new_files);
            let primary = GitError::Unsupported(format!("HEAD update failed: {err}"));
            return Err(checkout_failure(primary, rollback));
        }
        Ok(GitSwitchOutcome {
            branch: name.to_owned(),
            reference: target_ref,
            oid: target_oid,
            changed_paths: changed_paths.len(),
        })
    }

    /// Explicitly stages the listed files (changes, additions or deletions) in the Git index.
    /// The working tree is only read. An existing `index.lock` or unsupported index feature
    /// fails before any write.
    /// Explicit bulk stage-all using ignore-aware status. Builds the path set twice and refuses
    /// if the working tree, index or ignore-filtered untracked set changed between checks, or if
    /// ignore semantics could not be evaluated reliably. Existing staged entries are never
    /// cleared on refusal.
    pub fn stage_all(&mut self) -> Result<GitStageOutcome, GitError> {
        let first = self.status()?;
        if !first.conflicted.is_empty() {
            return Err(GitError::Unsupported(
                "unresolved conflicts must be handled before staging all changes".into(),
            ));
        }
        let paths_from = |status: &crate::repo::GitStatus| -> Vec<String> {
            let mut paths: Vec<String> = status
                .unstaged
                .iter()
                .map(|change| change.path.clone())
                .collect();
            paths.extend(status.untracked.iter().cloned());
            paths.sort();
            paths.dedup();
            paths
        };
        let paths = paths_from(&first);
        let second = self.status()?;
        if !second.conflicted.is_empty() || paths_from(&second) != paths {
            return Err(GitError::Unsupported(
                "working tree or ignore rules changed during preview; retry after inspecting status"
                    .into(),
            ));
        }
        if paths.is_empty() {
            return Ok(GitStageOutcome {
                paths: Vec::new(),
                object_count: 0,
            });
        }
        self.stage_paths(&paths)
    }

    /// Reset every staged path to HEAD in the index, leaving working files untouched.
    pub fn unstage_all(&mut self) -> Result<GitStageOutcome, GitError> {
        let status = self.status()?;
        if !status.conflicted.is_empty() {
            return Err(GitError::Unsupported(
                "unresolved conflicts must be handled before unstaging all changes".into(),
            ));
        }
        let paths: Vec<String> = status
            .staged
            .iter()
            .map(|change| change.path.clone())
            .collect();
        self.unstage_paths(&paths)
    }

    pub fn stage_paths(&mut self, paths: &[String]) -> Result<GitStageOutcome, GitError> {
        let work_tree = self
            .work_tree
            .clone()
            .ok_or_else(|| GitError::Unsupported("bare repository has no working tree".into()))?;
        if paths.is_empty() {
            return Ok(GitStageOutcome {
                paths: Vec::new(),
                object_count: 0,
            });
        }
        let (lock, mut index) = self.begin_index_write()?;
        let mut updated = Vec::new();
        let mut object_count = 0usize;
        for path in paths {
            validate_relative_path(path)?;
            let native = join_git_path(&work_tree, path);
            let metadata = match fs::symlink_metadata(&native) {
                Ok(metadata) => metadata,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    if index.entries.remove(path).is_some() {
                        updated.push(path.clone());
                        continue;
                    }
                    return Err(GitError::Unsupported(format!(
                        "path does not exist in the index or working tree: {path}"
                    )));
                }
                Err(err) => return Err(err.into()),
            };
            if metadata.is_dir() {
                return Err(GitError::Unsupported(format!(
                    "staging folders is not implemented; list files explicitly: {path}"
                )));
            }
            let (mode, content) = if metadata.file_type().is_symlink() {
                let target = fs::read_link(&native)?;
                (
                    0o120000u32,
                    target.to_string_lossy().into_owned().into_bytes(),
                )
            } else if metadata.is_file() {
                (file_mode(&metadata), fs::read(&native)?)
            } else {
                return Err(GitError::Unsupported(format!(
                    "special files cannot be staged: {path}"
                )));
            };
            let object_id = write_object(self, GitObjectKind::Blob, &content)?;
            let oid = hex_to_oid(&object_id)?;
            if index
                .entries
                .insert(
                    path.clone(),
                    IndexEntry {
                        mode,
                        oid,
                        flags: 0,
                    },
                )
                .is_none()
            {
                object_count = object_count.saturating_add(1);
            }
            if !updated.contains(path) {
                updated.push(path.clone());
            }
        }
        let bytes = serialize_index(&index.entries)?;
        lock.commit_bytes(&bytes, &self.git_dir.join("index"))?;
        Ok(GitStageOutcome {
            paths: updated,
            object_count,
        })
    }

    /// Resets listed index entries to HEAD (or removes them if HEAD has no such path). Never
    /// changes working tree files.
    pub fn unstage_paths(&mut self, paths: &[String]) -> Result<GitStageOutcome, GitError> {
        if self.work_tree.is_none() {
            return Err(GitError::Unsupported(
                "bare repository has no working tree".into(),
            ));
        }
        if paths.is_empty() {
            return Ok(GitStageOutcome {
                paths: Vec::new(),
                object_count: 0,
            });
        }
        let (lock, mut index) = self.begin_index_write()?;
        let head = self.head()?;
        let head_map = match &head.oid {
            Some(oid) => {
                let commit_oid = self.peel_to_commit(oid)?;
                self.commit_tree_map(&commit_oid)?
            }
            None => BTreeMap::new(),
        };
        let mut updated = Vec::new();
        for path in paths {
            validate_relative_path(path)?;
            match head_map.get(path) {
                Some(leaf) => {
                    let oid = hex_to_oid(&leaf.oid)?;
                    index.entries.insert(
                        path.clone(),
                        IndexEntry {
                            mode: leaf.mode,
                            oid,
                            flags: 0,
                        },
                    );
                }
                None => {
                    index.entries.remove(path);
                }
            }
            if !updated.contains(path) {
                updated.push(path.clone());
            }
        }
        let bytes = serialize_index(&index.entries)?;
        lock.commit_bytes(&bytes, &self.git_dir.join("index"))?;
        Ok(GitStageOutcome {
            paths: updated,
            object_count: 0,
        })
    }

    /// Creates a commit object from the current index tree and moves the symbolic HEAD branch
    /// ref with a lock/atomic rename. Does not modify the index or working tree, does not run
    /// hooks, and refuses unmerged indexes or detached HEAD.
    pub fn commit(
        &mut self,
        message: &str,
        identity: &GitIdentity,
    ) -> Result<GitCommitOutcome, GitError> {
        if self.work_tree.is_none() {
            return Err(GitError::Unsupported(
                "bare repository has no working tree".into(),
            ));
        }
        validate_identity(identity)?;
        let trimmed = message.trim_end_matches(['\r', '\n']);
        if trimmed.trim().is_empty() {
            return Err(GitError::Unsupported(
                "commit message must not be empty".into(),
            ));
        }
        for marker in [
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "BISECT_LOG",
        ] {
            if self.git_dir.join(marker).exists() {
                return Err(GitError::Unsupported(format!(
                    "repository operation {marker} is in progress; refusing to create a plain commit"
                )));
            }
        }
        let head = self.head()?;
        let Some(reference) = head.reference.clone() else {
            return Err(GitError::Unsupported(
                "committing a detached HEAD is not supported yet".into(),
            ));
        };
        if !is_safe_ref_name(&reference) || !reference.starts_with("refs/heads/") {
            return Err(GitError::Unsupported(
                "only local branch HEAD commits are supported yet".into(),
            ));
        }
        let index = self.read_index()?;
        if !index.conflicted.is_empty() {
            return Err(GitError::Unsupported(
                "unmerged index entries must be resolved before commit".into(),
            ));
        }
        let tree = write_index_tree(self, &index.entries)?;
        if let Some(parent_id) = &head.oid {
            let parent_commit = self.peek_commit(parent_id)?;
            if parent_commit.tree == tree {
                return Err(GitError::Unsupported(
                    "nothing to commit: index tree equals HEAD".into(),
                ));
            }
        }
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or_default();
        let mut body = format!("tree {tree}\n");
        if let Some(parent) = &head.oid {
            let peeled = self.peel_to_commit(parent)?;
            body.push_str(&format!("parent {peeled}\n"));
        }
        body.push_str(&format!(
            "author {} <{}> {seconds} +0000\ncommitter {} <{}> {seconds} +0000\n\n{}\n",
            identity.name, identity.email, identity.name, identity.email, trimmed
        ));
        let commit_id = write_object(self, GitObjectKind::Commit, body.as_bytes())?;
        let ref_path = self.common_dir.join(&reference);
        let lock_path = PathBuf::from(format!("{}.lock", ref_path.to_string_lossy()));
        let lock = FileLock::acquire(&lock_path)?;
        if self.resolve_ref(&reference, 0)? != head.oid {
            return Err(GitError::Unsupported(
                "branch ref changed concurrently; commit was not advanced".into(),
            ));
        }
        lock.commit_bytes(format!("{commit_id}\n").as_bytes(), &ref_path)?;
        Ok(GitCommitOutcome {
            commit: commit_id,
            tree,
            reference,
        })
    }

    fn peek_commit(&mut self, oid: &str) -> Result<crate::GitCommit, GitError> {
        let commit_oid = self.peel_to_commit(oid)?;
        self.read_commit(&commit_oid)
    }
}

fn ensure_index_writable(index: &GitIndex) -> Result<(), GitError> {
    if index.version != 2 {
        return Err(GitError::Unsupported(format!(
            "writing Git index version {} is not supported yet",
            index.version
        )));
    }
    if !index.conflicted.is_empty() {
        return Err(GitError::Unsupported(
            "index has unmerged entries; resolve conflicts in Git first".into(),
        ));
    }
    if index.mandatory_extensions {
        return Err(GitError::Unsupported(
            "index has mandatory extensions that this writer cannot preserve".into(),
        ));
    }
    if index
        .entries
        .values()
        .any(|entry| entry.flags & !0x0fff != 0)
    {
        return Err(GitError::Unsupported(
            "index has assume-valid/skip-worktree or other special entry flags".into(),
        ));
    }
    Ok(())
}

fn validate_relative_path(path: &str) -> Result<(), GitError> {
    if path.is_empty()
        || path.starts_with('/')
        || path.contains('\\')
        || path.contains(':')
        || path.chars().any(|ch| ch == '\0')
        || path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return Err(GitError::Unsupported(format!(
            "unsafe Git relative path: {path}"
        )));
    }
    Ok(())
}

fn validate_branch_name(name: &str) -> Result<(), GitError> {
    let invalid = name.is_empty()
        || name.trim() != name
        || name.starts_with('-')
        || name == "@"
        || name.starts_with('/')
        || name.ends_with('/')
        || name.ends_with('.')
        || name.ends_with(".lock")
        || name.contains("@{")
        || name.contains("..")
        || name.contains("//")
        || name.contains('\\')
        || name.chars().any(|ch| {
            ch.is_control() || matches!(ch, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\0')
        })
        || name
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.') || part.ends_with(".lock"));
    if invalid {
        return Err(GitError::Unsupported(format!(
            "invalid or unsafe Git branch name: {name}"
        )));
    }
    Ok(())
}

fn validate_identity(identity: &GitIdentity) -> Result<(), GitError> {
    let invalid = |text: &str| {
        text.trim().is_empty()
            || text.contains('<')
            || text.contains('>')
            || text.contains(['\n', '\r', '\0'])
    };
    if invalid(&identity.name) || invalid(&identity.email) {
        return Err(GitError::Unsupported(
            "Git identity name/email contains invalid characters or is empty".into(),
        ));
    }
    Ok(())
}

fn file_mode(metadata: &fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 != 0 {
            0o100755
        } else {
            0o100644
        }
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        0o100644
    }
}

fn serialize_index(entries: &BTreeMap<String, IndexEntry>) -> Result<Vec<u8>, GitError> {
    let count = u32::try_from(entries.len())
        .map_err(|_| GitError::Unsupported("too many index entries".into()))?;
    let mut out = Vec::new();
    out.extend_from_slice(b"DIRC");
    out.extend_from_slice(&2u32.to_be_bytes());
    out.extend_from_slice(&count.to_be_bytes());
    for (path, entry) in entries {
        validate_relative_path(path)?;
        let entry_start = out.len();
        // Stat cache fields are intentionally zeroed: Git rechecks content instead of trusting
        // stale timestamps. Correctness never depends on stat-cache freshness.
        // ctime(8) + mtime(8) + dev(4) + ino(4) before mode.
        out.extend_from_slice(&[0u8; 24]);
        out.extend_from_slice(&entry.mode.to_be_bytes());
        // uid(4) + gid(4) + working-tree size(4), also zeroed like the rest of the stat cache.
        out.extend_from_slice(&[0u8; 12]);
        out.extend_from_slice(&entry.oid);
        let name_len = u16::try_from(path.len())
            .map(|length| length.min(0x0fff))
            .unwrap_or(0x0fff);
        out.extend_from_slice(&name_len.to_be_bytes());
        out.extend_from_slice(path.as_bytes());
        out.push(0);
        while (out.len() - entry_start) % 8 != 0 {
            out.push(0);
        }
    }
    let mut hash = Sha1::new();
    hash.update(&out);
    out.extend_from_slice(&hash.finish());
    Ok(out)
}

fn write_index_tree(
    repo: &mut Repository,
    entries: &BTreeMap<String, IndexEntry>,
) -> Result<String, GitError> {
    let mut root: BTreeMap<String, TreeNode> = BTreeMap::new();
    for (path, entry) in entries {
        validate_relative_path(path)?;
        insert_tree_node(&mut root, path, entry)?;
    }
    write_tree_node(repo, &root)
}

fn insert_tree_node(
    map: &mut BTreeMap<String, TreeNode>,
    path: &str,
    entry: &IndexEntry,
) -> Result<(), GitError> {
    let parts: Vec<&str> = path.split('/').collect();
    let (first, rest) = parts
        .split_first()
        .ok_or_else(|| GitError::Unsupported("empty path in index tree".into()))?;
    if rest.is_empty() {
        if let Some(existing) = map.get(*first) {
            if matches!(existing, TreeNode::Dir(_)) {
                return Err(GitError::Unsupported(format!(
                    "index has both a file and folder named {first}"
                )));
            }
        }
        map.insert(
            (*first).to_owned(),
            TreeNode::Leaf {
                mode: entry.mode,
                oid: entry.oid,
            },
        );
        return Ok(());
    }
    let node = map
        .entry((*first).to_owned())
        .or_insert_with(|| TreeNode::Dir(BTreeMap::new()));
    let TreeNode::Dir(children) = node else {
        return Err(GitError::Unsupported(format!(
            "index path {path} is below a file named {first}"
        )));
    };
    insert_tree_node(children, rest.join("/").as_str(), entry)
}

fn tree_sort_key(name: &str, node: &TreeNode) -> Vec<u8> {
    let mut key = name.as_bytes().to_vec();
    if matches!(node, TreeNode::Dir(_)) {
        key.push(b'/');
    }
    key
}

fn write_tree_node(
    repo: &mut Repository,
    map: &BTreeMap<String, TreeNode>,
) -> Result<String, GitError> {
    let mut ordered: Vec<(&String, &TreeNode)> = map.iter().collect();
    ordered.sort_by_key(|(name, node)| tree_sort_key(name, node));
    let mut data = Vec::new();
    for (name, node) in ordered {
        let (mode, oid) = match node {
            TreeNode::Dir(children) => (0o040000u32, write_tree_node(repo, children)?),
            TreeNode::Leaf { mode, oid } => (*mode, crate::object::oid_to_hex(oid)),
        };
        if matches!(node, TreeNode::Leaf { mode, .. } if !matches!(*mode, 0o100644 | 0o100755 | 0o120000 | 0o160000))
        {
            return Err(GitError::Unsupported(format!(
                "unsupported index mode {mode:o} for {name}"
            )));
        }
        data.extend_from_slice(format!("{mode:o} ").as_bytes());
        data.extend_from_slice(name.as_bytes());
        data.push(0);
        data.extend_from_slice(&hex_to_oid(&oid)?);
    }
    write_object(repo, GitObjectKind::Tree, &data)
}

fn write_object(repo: &Repository, kind: GitObjectKind, data: &[u8]) -> Result<String, GitError> {
    let kind_text = match kind {
        GitObjectKind::Commit => "commit",
        GitObjectKind::Tree => "tree",
        GitObjectKind::Blob => "blob",
        GitObjectKind::Tag => "tag",
    };
    let header = format!("{kind_text} {}\0", data.len());
    let mut hash = Sha1::new();
    hash.update(header.as_bytes());
    hash.update(data);
    let raw_id = hash.finish();
    let id = crate::object::oid_to_hex(&raw_id);
    let dir = repo.common_dir.join("objects").join(&id[..2]);
    let target = dir.join(&id[2..]);
    if target.is_file() {
        return Ok(id);
    }
    fs::create_dir_all(&dir)?;
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(header.as_bytes())?;
    encoder.write_all(data)?;
    let compressed = encoder.finish()?;
    let nonce = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temporary = dir.join(format!(".tmp-foliotrail-{}-{nonce}", std::process::id()));
    let write_result = (|| -> Result<(), GitError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(&compressed)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_result {
        let _ = fs::remove_file(&temporary);
        return Err(err);
    }
    if let Err(err) = fs::rename(&temporary, &target) {
        let _ = fs::remove_file(&temporary);
        if !target.is_file() {
            return Err(err.into());
        }
    }
    // Read back and verify the compressed object we just wrote before callers reference it.
    let mut file = File::open(&target)?;
    let mut compressed_bytes = Vec::new();
    file.read_to_end(&mut compressed_bytes)?;
    let mut decoder = flate2::read::ZlibDecoder::new(compressed_bytes.as_slice());
    let mut inflated = Vec::new();
    decoder.read_to_end(&mut inflated)?;
    let expected = format!("{kind_text} {}\0", data.len());
    if inflated.len() != expected.len() + data.len()
        || !inflated.starts_with(expected.as_bytes())
        || &inflated[expected.len()..] != data
    {
        return Err(GitError::Corrupt(format!(
            "new Git object {id} failed read-back verification"
        )));
    }
    Ok(id)
}

fn git_blob_oid_bytes(content: &[u8]) -> String {
    let mut hash = Sha1::new();
    hash.update(format!("blob {}\0", content.len()).as_bytes());
    hash.update(content);
    let digest = hash.finish();
    crate::object::oid_to_hex(&digest)
}

fn index_entries_from_tree(
    map: &BTreeMap<String, GitLeaf>,
) -> Result<BTreeMap<String, IndexEntry>, GitError> {
    let mut entries = BTreeMap::new();
    for (path, leaf) in map {
        if !matches!(
            tree_entry_kind(leaf.mode),
            GitModeKind::Blob | GitModeKind::Executable
        ) {
            return Err(GitError::Unsupported(format!(
                "branch switch with unsupported tree entry: {path}"
            )));
        }
        entries.insert(
            path.clone(),
            IndexEntry {
                mode: leaf.mode,
                oid: hex_to_oid(&leaf.oid)?,
                flags: 0,
            },
        );
    }
    Ok(entries)
}

fn prune_empty_parents(work_tree: &Path, path: &str) {
    let mut parent = Path::new(path).parent();
    while let Some(relative) = parent {
        if relative.as_os_str().is_empty() {
            break;
        }
        let relative_text = relative.to_string_lossy();
        if fs::remove_dir(join_git_path(work_tree, &relative_text)).is_err() {
            break;
        }
        parent = relative.parent();
    }
}

fn write_worktree_file(
    work_tree: &Path,
    path: &str,
    mode: u32,
    bytes: &[u8],
) -> Result<(), GitError> {
    let target = join_git_path(work_tree, path);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)?;
    }
    let nonce = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temporary = target.with_file_name(format!(
        ".foliotrail-checkout-{}-{nonce}",
        std::process::id()
    ));
    let result = (|| -> Result<(), GitError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = fs::metadata(&temporary)?.permissions();
            permissions.set_mode(if mode == 0o100755 { 0o755 } else { 0o644 });
            fs::set_permissions(&temporary, permissions)?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        fs::rename(&temporary, &target)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn rollback_checkout(
    work_tree: &Path,
    backups: &[(String, u32, Vec<u8>)],
    new_files: &[(String, u32, Vec<u8>)],
) -> Result<(), String> {
    let mut errors = Vec::new();
    for (path, _, _) in new_files {
        let target = join_git_path(work_tree, path);
        if let Err(err) = fs::remove_file(&target) {
            if err.kind() != std::io::ErrorKind::NotFound {
                errors.push(format!("remove {path}: {err}"));
            }
        }
    }
    for (path, _, _) in new_files {
        prune_empty_parents(work_tree, path);
    }
    for (path, mode, bytes) in backups {
        if let Err(err) = write_worktree_file(work_tree, path, *mode, bytes) {
            errors.push(format!("restore {path}: {err}"));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

fn checkout_failure(primary: GitError, rollback: Result<(), String>) -> GitError {
    match rollback {
        Ok(()) => primary,
        Err(errors) => GitError::Corrupt(format!(
            "branch switch failed ({primary}); rollback also reported: {errors}"
        )),
    }
}

fn restore_file(lock_path: &Path, target: &Path, bytes: &[u8]) -> Result<(), GitError> {
    let lock = FileLock::acquire(lock_path)?;
    lock.commit_bytes(bytes, target)
}
