//! Read-only Git repository discovery, refs, index parsing, status and history graph.
//!
//! The reader never opens repository files for writing, never runs hooks and never invokes
//! `git.exe`. Tests may create isolated repositories with the system CLI and compare results.

use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::object::{
    hex_to_oid, parse_commit, parse_tree, tree_entry_kind, GitCommit, GitModeKind, GitObject,
    GitObjectKind, ObjectStore,
};
use crate::sha1::Sha1;
use crate::GitError;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitHead {
    /// Full ref name such as `refs/heads/main`, when HEAD is symbolic.
    pub reference: Option<String>,
    /// Commit id at HEAD, or None on an unborn branch.
    pub oid: Option<String>,
    /// Short symbolic branch name such as `main`.
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitRef {
    pub name: String,
    pub oid: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitChangeKind {
    Added,
    Modified,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitChange {
    pub path: String,
    pub kind: GitChangeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitGraph {
    pub head: GitHead,
    pub commits: Vec<GitCommit>,
    pub references: Vec<GitRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitStatus {
    pub head: GitHead,
    pub staged: Vec<GitChange>,
    pub unstaged: Vec<GitChange>,
    pub untracked: Vec<String>,
    pub conflicted: Vec<String>,
    pub index_version: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitLeaf {
    pub(crate) mode: u32,
    pub(crate) oid: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct IndexEntry {
    pub(crate) mode: u32,
    pub(crate) oid: [u8; 20],
    pub(crate) flags: u16,
}

impl IndexEntry {
    fn oid_hex(&self) -> String {
        crate::object::oid_to_hex(&self.oid)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct GitIndex {
    pub(crate) version: u32,
    pub(crate) entries: BTreeMap<String, IndexEntry>,
    pub(crate) conflicted: Vec<String>,
    pub(crate) mandatory_extensions: bool,
}

#[derive(Debug, Clone)]
pub struct Repository {
    pub(crate) git_dir: PathBuf,
    pub(crate) common_dir: PathBuf,
    pub(crate) work_tree: Option<PathBuf>,
    objects: ObjectStore,
    global_configs: Vec<PathBuf>,
}

impl Repository {
    /// Finds a repository from a folder (or file inside it), walking parents for `.git`.
    /// Read-only; it does not initialize anything.
    pub fn discover(path: &Path) -> Result<Self, GitError> {
        Self::discover_inner(path, crate::ignore::default_global_configs())
    }

    /// Discovery with explicit global Git config paths (used by isolated tests and tools; normal
    /// app discovery reads the environment's global config). An empty list disables global rules.
    pub fn discover_with_global_config(
        path: &Path,
        global_config: Option<&Path>,
    ) -> Result<Self, GitError> {
        let configs = global_config
            .map(|config| vec![config.to_path_buf()])
            .unwrap_or_default();
        Self::discover_inner(path, configs)
    }

    fn discover_inner(path: &Path, global_configs: Vec<PathBuf>) -> Result<Self, GitError> {
        let start = if path.is_file() {
            path.parent()
                .ok_or_else(|| GitError::NotRepository(path.display().to_string()))?
        } else {
            path
        };
        let start = fs::canonicalize(start)?;
        let mut current = Some(start.as_path());
        while let Some(dir) = current {
            let dotgit = dir.join(".git");
            if dotgit.is_dir() {
                return Self::from_gitdir(dotgit, Some(dir.to_path_buf()), global_configs);
            }
            if dotgit.is_file() {
                let text = fs::read_to_string(&dotgit)?;
                let rest = text
                    .trim()
                    .strip_prefix("gitdir:")
                    .ok_or_else(|| GitError::Corrupt(".git file has no gitdir pointer".into()))?;
                let raw = Path::new(rest.trim());
                let git_dir = if raw.is_absolute() {
                    raw.to_path_buf()
                } else {
                    dir.join(raw)
                };
                return Self::from_gitdir(git_dir, Some(dir.to_path_buf()), global_configs);
            }
            if dir.join("HEAD").is_file() && dir.join("objects").is_dir() {
                return Self::from_gitdir(dir.to_path_buf(), None, global_configs);
            }
            current = dir.parent();
        }
        Err(GitError::NotRepository(path.display().to_string()))
    }

    fn from_gitdir(
        git_dir: PathBuf,
        work_tree: Option<PathBuf>,
        global_configs: Vec<PathBuf>,
    ) -> Result<Self, GitError> {
        let git_dir = fs::canonicalize(git_dir)?;
        let common_dir = if git_dir.join("commondir").is_file() {
            let text = fs::read_to_string(git_dir.join("commondir"))?;
            let raw = Path::new(text.trim());
            let path = if raw.is_absolute() {
                raw.to_path_buf()
            } else {
                git_dir.join(raw)
            };
            fs::canonicalize(path)?
        } else {
            git_dir.clone()
        };
        let objects = ObjectStore::open(&common_dir.join("objects"))?;
        let work_tree = work_tree.map(fs::canonicalize).transpose()?;
        Ok(Self {
            git_dir,
            common_dir,
            work_tree,
            objects,
            global_configs,
        })
    }

    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    pub fn work_tree(&self) -> Option<&Path> {
        self.work_tree.as_deref()
    }

    pub fn head(&self) -> Result<GitHead, GitError> {
        let text = fs::read_to_string(self.git_dir.join("HEAD"))?;
        let trimmed = text.trim();
        if let Some(reference) = trimmed.strip_prefix("ref: ") {
            let reference = reference.trim().to_owned();
            let oid = self.resolve_ref(&reference, 0)?;
            let branch = reference.strip_prefix("refs/heads/").map(str::to_owned);
            return Ok(GitHead {
                reference: Some(reference),
                oid,
                branch,
            });
        }
        if trimmed.len() == 40 {
            return Ok(GitHead {
                reference: None,
                oid: Some(trimmed.to_owned()),
                branch: None,
            });
        }
        Err(GitError::Corrupt(
            "HEAD is neither a ref nor a commit id".into(),
        ))
    }

    pub(crate) fn resolve_ref(&self, name: &str, depth: usize) -> Result<Option<String>, GitError> {
        if depth > 8 {
            return Err(GitError::Corrupt("symbolic ref chain is too deep".into()));
        }
        let safe = is_safe_ref_name(name);
        if !safe {
            return Err(GitError::Corrupt(format!("unsafe git ref name: {name}")));
        }
        for base in [&self.git_dir, &self.common_dir] {
            let path = base.join(name);
            if path.is_file() {
                let text = fs::read_to_string(path)?;
                let trimmed = text.trim();
                if let Some(next) = trimmed.strip_prefix("ref: ") {
                    return self.resolve_ref(next.trim(), depth + 1);
                }
                if trimmed.len() == 40 {
                    return Ok(Some(trimmed.to_owned()));
                }
                return Err(GitError::Corrupt(format!("ref {name} has invalid content")));
            }
        }
        let packed = self.common_dir.join("packed-refs");
        if let Ok(text) = fs::read_to_string(packed) {
            for line in text.lines() {
                if line.starts_with('#') || line.starts_with('^') {
                    continue;
                }
                if let Some((oid, ref_name)) = line.split_once(' ') {
                    if ref_name.trim() == name && oid.len() == 40 {
                        return Ok(Some(oid.to_owned()));
                    }
                }
            }
        }
        Ok(None)
    }

    pub fn references(&self) -> Result<Vec<GitRef>, GitError> {
        let mut found: BTreeMap<String, String> = BTreeMap::new();
        for root in ["refs/heads", "refs/tags"] {
            let dir = self.common_dir.join(root);
            if dir.is_dir() {
                collect_loose_refs(&dir, root, &mut found)?;
            }
        }
        if let Ok(text) = fs::read_to_string(self.common_dir.join("packed-refs")) {
            for line in text.lines() {
                if line.starts_with('#') || line.starts_with('^') {
                    continue;
                }
                if let Some((oid, name)) = line.split_once(' ') {
                    let name = name.trim();
                    if (name.starts_with("refs/heads/") || name.starts_with("refs/tags/"))
                        && oid.len() == 40
                    {
                        found
                            .entry(name.to_owned())
                            .or_insert_with(|| oid.to_owned());
                    }
                }
            }
        }
        Ok(found
            .into_iter()
            .map(|(name, oid)| GitRef { name, oid })
            .collect())
    }

    pub fn head_commit(&mut self) -> Result<Option<GitCommit>, GitError> {
        let head = self.head()?;
        let Some(oid) = head.oid else {
            return Ok(None);
        };
        let commit_oid = self.peel_to_commit(&oid)?;
        let object = self.objects.read_object(&commit_oid)?;
        if object.kind != GitObjectKind::Commit {
            return Err(GitError::Corrupt(format!(
                "{commit_oid} is not a commit object"
            )));
        }
        Ok(Some(parse_commit(&commit_oid, &object.data)?))
    }

    pub(crate) fn read_object_for_write(&mut self, oid: &str) -> Result<GitObject, GitError> {
        self.objects.read_object(oid)
    }

    pub(crate) fn peel_to_commit(&mut self, oid: &str) -> Result<String, GitError> {
        let mut current = oid.to_owned();
        for _ in 0..8 {
            let object = self.objects.read_object(&current)?;
            match object.kind {
                GitObjectKind::Commit => return Ok(current),
                GitObjectKind::Tag => {
                    let text = String::from_utf8_lossy(&object.data);
                    let next = text
                        .lines()
                        .find_map(|line| line.strip_prefix("object "))
                        .ok_or_else(|| {
                            GitError::Corrupt("tag object has no target object".into())
                        })?;
                    current = next.trim().to_owned();
                }
                _ => {
                    return Err(GitError::Corrupt(format!(
                        "object {current} cannot be peeled to a commit"
                    )))
                }
            }
        }
        Err(GitError::Corrupt("tag chain is too deep".into()))
    }

    pub fn graph(&mut self, limit: usize) -> Result<GitGraph, GitError> {
        let head = self.head()?;
        let references = self.references()?;
        let mut commits = Vec::new();
        if let Some(oid) = &head.oid {
            let start = self.peel_to_commit(oid)?;
            let start_commit = self.read_commit(&start)?;
            let mut queue: BinaryHeap<(i64, String)> = BinaryHeap::new();
            queue.push((start_commit.committed_ms, start));
            let mut seen = HashSet::new();
            let mut loaded: HashMap<String, GitCommit> = HashMap::new();
            loaded.insert(start_commit.id.clone(), start_commit);
            let limit = limit.min(10_000);
            while let Some((_, id)) = queue.pop() {
                if commits.len() >= limit {
                    break;
                }
                if !seen.insert(id.clone()) {
                    continue;
                }
                let Some(commit) = loaded.remove(&id) else {
                    continue;
                };
                for parent in &commit.parents {
                    if seen.contains(parent) || loaded.contains_key(parent) {
                        continue;
                    }
                    if let Ok(parent_commit) = self.read_commit(parent) {
                        queue.push((parent_commit.committed_ms, parent.clone()));
                        loaded.insert(parent.clone(), parent_commit);
                    }
                }
                commits.push(commit);
            }
        }
        Ok(GitGraph {
            head,
            commits,
            references,
        })
    }

    pub(crate) fn read_commit(&mut self, oid: &str) -> Result<GitCommit, GitError> {
        let object = self.objects.read_object(oid)?;
        if object.kind != GitObjectKind::Commit {
            return Err(GitError::Corrupt(format!("{oid} is not a commit object")));
        }
        parse_commit(oid, &object.data)
    }

    pub(crate) fn flatten_tree(
        &mut self,
        tree_oid: &str,
        prefix: &str,
        out: &mut BTreeMap<String, GitLeaf>,
    ) -> Result<(), GitError> {
        let object = self.objects.read_object(tree_oid)?;
        if object.kind != GitObjectKind::Tree {
            return Err(GitError::Corrupt(format!(
                "{tree_oid} is not a tree object"
            )));
        }
        for entry in parse_tree(&object.data)? {
            let path = if prefix.is_empty() {
                entry.name.clone()
            } else {
                format!("{prefix}/{}", entry.name)
            };
            if tree_entry_kind(entry.mode) == GitModeKind::Tree {
                self.flatten_tree(&entry.oid, &path, out)?;
            } else {
                out.insert(
                    path,
                    GitLeaf {
                        mode: entry.mode,
                        oid: entry.oid,
                    },
                );
            }
        }
        Ok(())
    }

    pub(crate) fn commit_tree_map(
        &mut self,
        commit_oid: &str,
    ) -> Result<BTreeMap<String, GitLeaf>, GitError> {
        let commit = self.read_commit(commit_oid)?;
        let mut out = BTreeMap::new();
        self.flatten_tree(&commit.tree, "", &mut out)?;
        Ok(out)
    }

    pub(crate) fn read_index(&self) -> Result<GitIndex, GitError> {
        let path = self.git_dir.join("index");
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Ok(GitIndex {
                    version: 2,
                    entries: BTreeMap::new(),
                    conflicted: Vec::new(),
                    mandatory_extensions: false,
                })
            }
            Err(err) => return Err(err.into()),
        };
        parse_index(&bytes)
    }

    pub fn status(&mut self) -> Result<GitStatus, GitError> {
        let work_tree = self
            .work_tree
            .clone()
            .ok_or_else(|| GitError::Unsupported("bare repository has no working tree".into()))?;
        let head = self.head()?;
        let index = self.read_index()?;
        let head_map = match &head.oid {
            Some(oid) => {
                let commit_oid = self.peel_to_commit(oid)?;
                self.commit_tree_map(&commit_oid)?
            }
            None => BTreeMap::new(),
        };
        let index_map: BTreeMap<String, GitLeaf> = index
            .entries
            .iter()
            .map(|(path, entry)| {
                (
                    path.clone(),
                    GitLeaf {
                        mode: entry.mode,
                        oid: entry.oid_hex(),
                    },
                )
            })
            .collect();
        let staged = diff_leaves(&head_map, &index_map);
        let mut unstaged = Vec::new();
        for (path, entry) in &index.entries {
            let native = join_git_path(&work_tree, path);
            let metadata = match fs::symlink_metadata(&native) {
                Ok(metadata) => metadata,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    unstaged.push(GitChange {
                        path: path.clone(),
                        kind: GitChangeKind::Deleted,
                    });
                    continue;
                }
                Err(err) => return Err(err.into()),
            };
            let expected_kind = tree_entry_kind(entry.mode);
            if expected_kind == GitModeKind::Submodule {
                continue;
            }
            let actual_kind = if metadata.file_type().is_symlink() {
                GitModeKind::Symlink
            } else if metadata.is_dir() {
                unstaged.push(GitChange {
                    path: path.clone(),
                    kind: GitChangeKind::Modified,
                });
                continue;
            } else {
                executable_kind(&metadata)
            };
            let same_kind = match (expected_kind, actual_kind) {
                (GitModeKind::Blob, GitModeKind::Executable)
                | (GitModeKind::Executable, GitModeKind::Blob) => true,
                (left, right) => left == right,
            };
            if !same_kind {
                unstaged.push(GitChange {
                    path: path.clone(),
                    kind: GitChangeKind::Modified,
                });
                continue;
            }
            let content = if actual_kind == GitModeKind::Symlink {
                match fs::read_link(&native) {
                    Ok(target) => target.to_string_lossy().into_owned().into_bytes(),
                    Err(_) => {
                        unstaged.push(GitChange {
                            path: path.clone(),
                            kind: GitChangeKind::Modified,
                        });
                        continue;
                    }
                }
            } else {
                match fs::read(&native) {
                    Ok(bytes) => bytes,
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                        unstaged.push(GitChange {
                            path: path.clone(),
                            kind: GitChangeKind::Deleted,
                        });
                        continue;
                    }
                    Err(err) => return Err(err.into()),
                }
            };
            if git_blob_oid(&content) != entry.oid_hex() {
                unstaged.push(GitChange {
                    path: path.clone(),
                    kind: GitChangeKind::Modified,
                });
            }
        }
        let tracked: BTreeSet<String> = index
            .entries
            .keys()
            .chain(index.conflicted.iter())
            .cloned()
            .collect();
        let untracked = crate::ignore::collect_untracked(
            &work_tree,
            &self.git_dir,
            &self.common_dir,
            &self.global_configs,
            &tracked,
        )?;
        unstaged.sort_by(|left, right| left.path.cmp(&right.path));
        Ok(GitStatus {
            head,
            staged,
            unstaged,
            untracked,
            conflicted: index.conflicted,
            index_version: index.version,
        })
    }

    /// Read-only tree diff between two commits. An empty `from` compares against the empty tree.
    pub fn diff_commits(&mut self, from: &str, to: &str) -> Result<Vec<GitChange>, GitError> {
        let old = if from.is_empty() {
            BTreeMap::new()
        } else {
            let commit_oid = self.peel_to_commit(from)?;
            self.commit_tree_map(&commit_oid)?
        };
        let new_commit = self.peel_to_commit(to)?;
        let new = self.commit_tree_map(&new_commit)?;
        Ok(diff_leaves(&old, &new))
    }
}

pub(crate) fn is_safe_ref_name(name: &str) -> bool {
    if name.is_empty() || name.contains('\\') || name.starts_with('/') || name.contains("..") {
        return false;
    }
    Path::new(name)
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
}

fn collect_loose_refs(
    dir: &Path,
    prefix: &str,
    found: &mut BTreeMap<String, String>,
) -> Result<(), GitError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let full = format!("{prefix}/{name}");
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_loose_refs(&entry.path(), &full, found)?;
        } else if file_type.is_file() {
            let text = fs::read_to_string(entry.path())?;
            let trimmed = text.trim();
            if trimmed.len() == 40 {
                found.insert(full, trimmed.to_owned());
            }
        }
    }
    Ok(())
}

pub(crate) fn join_git_path(root: &Path, path: &str) -> PathBuf {
    let mut out = root.to_path_buf();
    for part in path.split('/') {
        out.push(part);
    }
    out
}

fn executable_kind(metadata: &fs::Metadata) -> GitModeKind {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o111 != 0 {
            GitModeKind::Executable
        } else {
            GitModeKind::Blob
        }
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        GitModeKind::Blob
    }
}

fn git_blob_oid(content: &[u8]) -> String {
    let mut hash = Sha1::new();
    hash.update(format!("blob {}\0", content.len()).as_bytes());
    hash.update(content);
    let digest = hash.finish();
    let mut out = String::with_capacity(40);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn diff_leaves(old: &BTreeMap<String, GitLeaf>, new: &BTreeMap<String, GitLeaf>) -> Vec<GitChange> {
    let mut paths = BTreeSet::new();
    paths.extend(old.keys().cloned());
    paths.extend(new.keys().cloned());
    let mut changes = Vec::new();
    for path in paths {
        let change = match (old.get(&path), new.get(&path)) {
            (None, Some(_)) => Some(GitChangeKind::Added),
            (Some(_), None) => Some(GitChangeKind::Deleted),
            (Some(before), Some(after)) if before.oid != after.oid || before.mode != after.mode => {
                Some(GitChangeKind::Modified)
            }
            _ => None,
        };
        if let Some(kind) = change {
            changes.push(GitChange { path, kind });
        }
    }
    changes
}

fn be_u16(bytes: &[u8]) -> u16 {
    let mut raw = [0u8; 2];
    raw.copy_from_slice(&bytes[..2]);
    u16::from_be_bytes(raw)
}

fn be_u32(bytes: &[u8]) -> u32 {
    let mut raw = [0u8; 4];
    raw.copy_from_slice(&bytes[..4]);
    u32::from_be_bytes(raw)
}

fn looks_like_extension(bytes: &[u8], pos: usize, trailer: usize) -> bool {
    if pos + 8 > trailer {
        return false;
    }
    let signature = &bytes[pos..pos + 4];
    if !signature.iter().all(u8::is_ascii_alphabetic) {
        return false;
    }
    let size = be_u32(&bytes[pos + 4..pos + 8]) as usize;
    pos.saturating_add(8).saturating_add(size) <= trailer
}

fn parse_index(bytes: &[u8]) -> Result<GitIndex, GitError> {
    if bytes.len() < 12 + 20 {
        return Err(GitError::Corrupt("Git index is too short".into()));
    }
    if &bytes[..4] != b"DIRC" {
        return Err(GitError::Corrupt("Git index signature is invalid".into()));
    }
    let version = be_u32(&bytes[4..8]);
    if version != 2 && version != 3 {
        return Err(GitError::Unsupported(format!(
            "Git index version {version} is not supported yet"
        )));
    }
    let trailer = bytes.len() - 20;
    let mut pos = 12usize;
    let mut entries = BTreeMap::new();
    let mut conflicted = BTreeSet::new();
    while pos + 62 <= trailer {
        if looks_like_extension(bytes, pos, trailer) {
            break;
        }
        let entry_start = pos;
        let mode = be_u32(&bytes[pos + 24..pos + 28]);
        let mut oid = [0u8; 20];
        oid.copy_from_slice(&bytes[pos + 40..pos + 60]);
        let flags = be_u16(&bytes[pos + 60..pos + 62]);
        let stage = ((flags >> 12) & 0x3) as u8;
        let extended = flags & 0x4000 != 0;
        let name_len = usize::from(flags & 0x0fff);
        let mut name_start = pos + 62;
        if version >= 3 && extended {
            name_start += 2;
            if name_start > trailer {
                return Err(GitError::Corrupt(
                    "Git index extended flags are truncated".into(),
                ));
            }
        }
        let name_end = if name_len < 0x0fff {
            name_start.saturating_add(name_len)
        } else {
            bytes[name_start..trailer]
                .iter()
                .position(|byte| *byte == 0)
                .map_or(trailer, |length| name_start + length)
        };
        if name_end >= trailer || bytes[name_end] != 0 {
            return Err(GitError::Corrupt(
                "Git index entry name is malformed".into(),
            ));
        }
        let name = std::str::from_utf8(&bytes[name_start..name_end])
            .map_err(|_| GitError::Unsupported("non-UTF8 Git index path".into()))?
            .to_owned();
        let entry_len = name_end - entry_start + 1;
        let padded = (entry_len + 7) & !7;
        let next = entry_start.saturating_add(padded);
        if next > trailer || next <= entry_start {
            return Err(GitError::Corrupt(
                "Git index entry length is invalid".into(),
            ));
        }
        pos = next;
        if stage == 0 {
            entries.insert(name, IndexEntry { mode, oid, flags });
        } else {
            conflicted.insert(name);
        }
    }
    let mut mandatory_extensions = false;
    while pos + 8 <= trailer {
        let signature = &bytes[pos..pos + 4];
        let size = be_u32(&bytes[pos + 4..pos + 8]) as usize;
        let Some(end) = pos.checked_add(8).and_then(|start| start.checked_add(size)) else {
            return Err(GitError::Corrupt(
                "Git index extension size overflows".into(),
            ));
        };
        if end > trailer {
            return Err(GitError::Corrupt("Git index extension is truncated".into()));
        }
        if signature.first().is_some_and(u8::is_ascii_lowercase) {
            mandatory_extensions = true;
        }
        pos = end;
    }
    Ok(GitIndex {
        version,
        entries,
        conflicted: conflicted.into_iter().collect(),
        mandatory_extensions,
    })
}

/// Utility used by tests and future callers: does this path look like a valid object id?
pub fn is_object_id(text: &str) -> bool {
    text.len() == 40 && hex_to_oid(text).is_ok()
}
