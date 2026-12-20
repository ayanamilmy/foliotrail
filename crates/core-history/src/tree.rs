//! Folder tree manifests, incremental capture, content hashing and change detection.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    Change, ChangeKind, DiffSummary, FolderEntry, FolderPreview, HistoryError, SnapshotId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    File,
    Directory,
    Symlink,
}

impl EntryKind {
    pub const fn is_dir(self) -> bool {
        matches!(self, Self::Directory)
    }
}

/// One relative path in a saved folder tree. Paths always use `/` separators.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreeEntry {
    pub kind: EntryKind,
    pub size: u64,
    /// File modification time in Unix milliseconds. Directories and links use zero so metadata
    /// churn on folders never looks like user content change.
    #[serde(default)]
    pub modified_ms: i64,
    /// SHA-256 content address for files and symlink targets; `None` for directories.
    #[serde(default)]
    pub blob: Option<String>,
    /// Opaque platform identity `(volume, file index)` used for fast incremental scans and
    /// rename detection. It is intentionally ignored by content equality.
    #[serde(default)]
    pub file_id: Option<String>,
    /// Non-None when this entry has metadata or semantics FolioTrail cannot faithfully restore
    /// (links, uncommon Windows attributes, missing stable identity). Plans containing such an
    /// entry are only allowed to use save-as, never destructive replace.
    #[serde(default)]
    pub fidelity: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tree {
    pub entries: BTreeMap<String, TreeEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedEntry {
    pub path: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ScanOutcome {
    pub tree: Tree,
    pub skipped: Vec<SkippedEntry>,
}

impl Tree {
    pub fn file_count(&self) -> usize {
        self.entries
            .values()
            .filter(|entry| entry.kind == EntryKind::File)
            .count()
    }

    pub fn total_bytes(&self) -> u64 {
        self.entries
            .values()
            .filter(|entry| entry.kind == EntryKind::File)
            .map(|entry| entry.size)
            .sum()
    }

    pub fn entry(&self, path: &str) -> Option<&TreeEntry> {
        self.entries.get(path)
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Stable content-addressed id for a manifest. `BTreeMap` makes serialization deterministic.
pub fn tree_hash(tree: &Tree) -> Result<String, HistoryError> {
    let bytes = serde_json::to_vec(tree)?;
    Ok(sha256_hex(&bytes))
}

pub fn entries_same_content(a: &TreeEntry, b: &TreeEntry) -> bool {
    if a.kind != b.kind {
        return false;
    }
    match a.kind {
        EntryKind::Directory => true,
        EntryKind::File | EntryKind::Symlink => a.blob == b.blob && a.size == b.size,
    }
}

pub fn trees_content_equal(a: &Tree, b: &Tree) -> bool {
    if a.entries.len() != b.entries.len() {
        return false;
    }
    a.entries.iter().all(|(path, left)| {
        b.entries
            .get(path)
            .is_some_and(|right| entries_same_content(left, right))
    })
}

fn entry_identity(entry: &TreeEntry) -> String {
    format!(
        "{:?}:{}:{}",
        entry.kind,
        entry.size,
        entry.blob.as_deref().unwrap_or("")
    )
}

fn normalize_rel_path(raw: &str) -> Result<String, HistoryError> {
    let replaced = raw.replace('\\', "/");
    let trimmed = replaced.trim_matches('/');
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    let mut parts = Vec::new();
    for part in trimmed.split('/') {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.contains('\0')
            || part.contains(':')
        {
            return Err(HistoryError::Invalid(format!(
                "unsafe relative folder path: {raw}"
            )));
        }
        parts.push(part);
    }
    Ok(parts.join("/"))
}

fn object_file(objects_dir: &Path, blob: &str) -> Result<PathBuf, HistoryError> {
    if blob.len() != 64 || !blob.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(HistoryError::Corrupt(format!(
            "invalid content address: {blob}"
        )));
    }
    Ok(objects_dir.join(&blob[..2]).join(&blob[2..]))
}

/// Hashes a file from a fresh open without trusting any cache. Used for object integrity checks.
pub(crate) fn hash_file_path(path: &Path) -> Result<(String, u64), HistoryError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        total = total.saturating_add(read as u64);
    }
    Ok((format!("{:x}", hasher.finalize()), total))
}

/// Validates a content-addressed object and returns its path. Any missing, truncated or
/// bit-flipped object is a hard integrity error; callers must not materialize it.
pub(crate) fn verify_blob_file(objects_dir: &Path, blob: &str) -> Result<PathBuf, HistoryError> {
    let path = object_file(objects_dir, blob)?;
    let metadata = fs::metadata(&path).map_err(|err| {
        if err.kind() == io::ErrorKind::NotFound {
            HistoryError::Corrupt(format!("content object is missing: {blob}"))
        } else {
            HistoryError::Io(err)
        }
    })?;
    if !metadata.is_file() {
        return Err(HistoryError::Corrupt(format!(
            "content object is not a regular file: {blob}"
        )));
    }
    let (actual, size) = hash_file_path(&path)?;
    if actual != blob || size != metadata.len() {
        return Err(HistoryError::Corrupt(format!(
            "content object failed SHA-256 verification: {blob} (got {actual})"
        )));
    }
    Ok(path)
}

fn quarantine_corrupt_object(objects_dir: &Path, dest: &Path, blob: &str) {
    let quarantine = objects_dir.join(".quarantine");
    if fs::create_dir_all(&quarantine).is_err() {
        return;
    }
    let target = quarantine.join(format!("{blob}-{}.corrupt", uuid::Uuid::new_v4()));
    let _ = fs::rename(dest, target);
}

/// Stores one file in the content-addressed object directory, deduplicating by SHA-256.
/// Existing objects are verified and reused without creating or syncing a temporary file; this
/// preserves the trust boundary while avoiding an fsync+copy for every unchanged file.
pub(crate) fn store_file_object(
    objects_dir: &Path,
    source: &Path,
    verified_objects: &Mutex<std::collections::HashSet<String>>,
) -> Result<(String, u64), HistoryError> {
    let (blob, total) = hash_file_path(source)?;
    let dest = object_file(objects_dir, &blob)?;
    if dest.exists() {
        let already_verified = verified_objects.lock().is_ok_and(|set| set.contains(&blob));
        if already_verified {
            return Ok((blob, total));
        }
        let existing_ok = hash_file_path(&dest)
            .map(|(hash, size)| hash == blob && size == total)
            .unwrap_or(false);
        if existing_ok {
            if let Ok(mut set) = verified_objects.lock() {
                set.insert(blob.clone());
            }
            return Ok((blob, total));
        }
        quarantine_corrupt_object(objects_dir, &dest, &blob);
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_dir = objects_dir.join(".tmp");
    fs::create_dir_all(&tmp_dir)?;
    let tmp_path = tmp_dir.join(format!("{}.part", uuid::Uuid::new_v4()));
    let mut source_file = File::open(source)?;
    let mut tmp_file = File::create(&tmp_path)?;
    let mut hasher = Sha256::new();
    let mut written = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    let write_result = (|| -> Result<(), HistoryError> {
        loop {
            let read = source_file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            tmp_file.write_all(&buffer[..read])?;
            hasher.update(&buffer[..read]);
            written = written.saturating_add(read as u64);
        }
        tmp_file.sync_all()?;
        drop(tmp_file);
        let actual = format!("{:x}", hasher.finalize());
        if actual != blob || written != total {
            return Err(HistoryError::ChangedDuringRead(format!(
                "{} changed while copying to the content store",
                source.display()
            )));
        }
        match fs::rename(&tmp_path, &dest) {
            Ok(()) => Ok(()),
            Err(_err) if dest.exists() => {
                let existing_ok = hash_file_path(&dest)
                    .map(|(hash, size)| hash == blob && size == total)
                    .unwrap_or(false);
                if existing_ok {
                    let _ = fs::remove_file(&tmp_path);
                    Ok(())
                } else {
                    quarantine_corrupt_object(objects_dir, &dest, &blob);
                    match fs::rename(&tmp_path, &dest) {
                        Ok(()) => Ok(()),
                        Err(second) => {
                            let _ = fs::remove_file(&tmp_path);
                            Err(second.into())
                        }
                    }
                }
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp_path);
                Err(err.into())
            }
        }
    })();
    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }
    if let Ok(mut set) = verified_objects.lock() {
        set.insert(blob.clone());
    }
    Ok((blob, total))
}

/// Stores small in-memory bytes (symlink targets) in the same deduplicated object directory.
pub(crate) fn store_bytes_object(
    objects_dir: &Path,
    bytes: &[u8],
) -> Result<(String, u64), HistoryError> {
    let blob = sha256_hex(bytes);
    let dest = object_file(objects_dir, &blob)?;
    if dest.exists() {
        let existing_ok = hash_file_path(&dest)
            .map(|(hash, size)| hash == blob && size == bytes.len() as u64)
            .unwrap_or(false);
        if existing_ok {
            return Ok((blob, bytes.len() as u64));
        }
        quarantine_corrupt_object(objects_dir, &dest, &blob);
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_dir = objects_dir.join(".tmp");
    fs::create_dir_all(&tmp_dir)?;
    let tmp_path = tmp_dir.join(format!("{}.part", uuid::Uuid::new_v4()));
    let write_res = (|| -> Result<(), HistoryError> {
        let mut file = File::create(&tmp_path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        match fs::rename(&tmp_path, &dest) {
            Ok(()) => Ok(()),
            Err(_) if dest.exists() => {
                let _ = fs::remove_file(&tmp_path);
                Ok(())
            }
            Err(err) => Err(err.into()),
        }
    })();
    if write_res.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_res.map(|()| (blob, bytes.len() as u64))
}

fn modified_ms(meta: &fs::Metadata) -> i64 {
    meta.modified().ok().map(system_time_ms).unwrap_or_default()
}

fn system_time_ms(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
        Err(err) => -i64::try_from(err.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

#[cfg(unix)]
fn file_identity(meta: &fs::Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    Some(format!("{}:{}", meta.dev(), meta.ino()))
}

fn file_identity_for_path(path: &Path, meta: &fs::Metadata) -> Option<String> {
    #[cfg(windows)]
    {
        let _ = meta;
        os_win::query_path_file_identity_sync(path)
    }
    #[cfg(unix)]
    {
        let _ = path;
        file_identity(meta)
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (path, meta);
        None
    }
}

/// Reparse points include symlinks, directory junctions and cloud placeholders. We never follow
/// them during history scans: junctions can cycle, and following cloud placeholders could
/// hydrate remote files. Readable links are stored as link targets; unreadable reparse entries
/// are skipped consistently (so restore compares like-for-like and leaves them alone).
fn is_reparse_point(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        false
    }
}

fn fidelity_issue(
    meta: &fs::Metadata,
    kind: EntryKind,
    file_id: &Option<String>,
) -> Option<String> {
    let _ = meta; // Used only by the Windows attribute fidelity check below.
    if kind == EntryKind::Symlink {
        return Some(
            "link/reparse-point metadata cannot be faithfully recreated by replace".into(),
        );
    }
    if file_id.is_none() {
        return Some("stable file identity is unavailable, so ownership cannot be proven".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const ALLOWED: u32 = 0x10 | 0x20 | 0x80; // DIRECTORY | ARCHIVE | NORMAL
        let unsupported = meta.file_attributes() & !ALLOWED;
        if unsupported != 0 {
            return Some(format!(
                "Windows file attributes 0x{unsupported:x} are not preserved by history replace"
            ));
        }
    }
    None
}

fn read_and_store_stable_file(
    path: &Path,
    objects_dir: &Path,
    strict: bool,
    verified_objects: &Mutex<std::collections::HashSet<String>>,
) -> Result<(String, u64, i64, Option<String>), HistoryError> {
    for _attempt in 0..3 {
        let before = fs::symlink_metadata(path)?;
        if !before.is_file() {
            return Err(HistoryError::ChangedDuringRead(format!(
                "{} stopped being a regular file while scanning",
                path.display()
            )));
        }
        let id_before = file_identity_for_path(path, &before);
        let (blob, total) = store_file_object(objects_dir, path, verified_objects)?;
        let after = fs::symlink_metadata(path)?;
        let id_after = file_identity_for_path(path, &after);
        let stable = after.is_file()
            && before.len() == after.len()
            && before.modified().ok() == after.modified().ok()
            && total == after.len()
            && id_before == id_after;
        if !stable {
            continue;
        }
        if strict {
            let (second_blob, second_size) = hash_file_path(path)?;
            let after_second = fs::symlink_metadata(path)?;
            let id_after_second = file_identity_for_path(path, &after_second);
            let still_same = second_blob == blob
                && second_size == total
                && after_second.len() == after.len()
                && after_second.modified().ok() == after.modified().ok()
                && id_after_second == id_before;
            if !still_same {
                continue;
            }
        }
        return Ok((blob, total, modified_ms(&after), id_before));
    }
    Err(HistoryError::ChangedDuringRead(path.display().to_string()))
}

/// Scans a live folder with no stat cache: every regular file is read and SHA-256 hashed.
/// Stable identity and pre/post metadata detect path replacement and concurrent edits. The
/// strict variant additionally hashes each file twice; it is used for restore plans, coverage
/// boundaries and final verification where a mixed read could hide data loss.
pub(crate) fn scan_live_tree(
    root: &Path,
    _parent: Option<&Tree>,
    objects_dir: &Path,
    exclude: Option<&Path>,
    verified_objects: &Mutex<std::collections::HashSet<String>>,
) -> Result<Tree, HistoryError> {
    Ok(scan_live_tree_checked(root, objects_dir, exclude, false, verified_objects)?.tree)
}

pub(crate) fn scan_live_tree_strict(
    root: &Path,
    _parent: Option<&Tree>,
    objects_dir: &Path,
    exclude: Option<&Path>,
    verified_objects: &Mutex<std::collections::HashSet<String>>,
) -> Result<ScanOutcome, HistoryError> {
    scan_live_tree_checked(root, objects_dir, exclude, true, verified_objects)
}

fn scan_live_tree_checked(
    root: &Path,
    objects_dir: &Path,
    exclude: Option<&Path>,
    strict: bool,
    verified_objects: &Mutex<std::collections::HashSet<String>>,
) -> Result<ScanOutcome, HistoryError> {
    let mut output = Tree::default();
    let mut skipped = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for child in fs::read_dir(&dir)? {
            let child = child?;
            let path = child.path();
            if exclude.is_some_and(|excluded| path == excluded) {
                continue;
            }
            let name = child.file_name().to_string_lossy().into_owned();
            // Git metadata belongs to the native Git backend, never to FolioTrail's own DAG.
            // Skipping it also prevents history restore from ever touching index/refs/objects.
            if name.eq_ignore_ascii_case(".git") {
                continue;
            }
            let rel = match path.strip_prefix(root) {
                Ok(relative) => relative
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/"),
                Err(_) => name,
            };
            if rel.is_empty() {
                continue;
            }
            let meta = fs::symlink_metadata(&path)?;
            let kind = if meta.file_type().is_symlink() || is_reparse_point(&meta) {
                EntryKind::Symlink
            } else if meta.is_dir() {
                EntryKind::Directory
            } else {
                EntryKind::File
            };
            let file_id = file_identity_for_path(&path, &meta);
            let fidelity = fidelity_issue(&meta, kind, &file_id);
            match kind {
                EntryKind::Directory => {
                    output.entries.insert(
                        rel,
                        TreeEntry {
                            kind,
                            size: 0,
                            modified_ms: 0,
                            blob: None,
                            file_id,
                            fidelity,
                        },
                    );
                    stack.push(path);
                }
                EntryKind::File => {
                    let (blob, total, mtime, stable_id) =
                        read_and_store_stable_file(&path, objects_dir, strict, verified_objects)?;
                    output.entries.insert(
                        rel,
                        TreeEntry {
                            kind,
                            size: total,
                            modified_ms: mtime,
                            blob: Some(blob),
                            file_id: stable_id,
                            fidelity,
                        },
                    );
                }
                EntryKind::Symlink => {
                    let Ok(target) = fs::read_link(&path) else {
                        // Unsupported reparse type (for example a cloud placeholder): never
                        // hydrate or follow it. Keep a durable note for plan fidelity checks.
                        skipped.push(SkippedEntry {
                            path: rel,
                            reason: "unsupported reparse point (not read, not hydrated)".into(),
                        });
                        continue;
                    };
                    let bytes = target.to_string_lossy().as_bytes().to_vec();
                    let (blob, size) = store_bytes_object(objects_dir, &bytes)?;
                    output.entries.insert(
                        rel,
                        TreeEntry {
                            kind,
                            size,
                            modified_ms: 0,
                            blob: Some(blob),
                            file_id,
                            fidelity,
                        },
                    );
                }
            }
        }
    }
    Ok(ScanOutcome {
        tree: output,
        skipped,
    })
}

/// Computes user-visible changes from `old` → `new`, detecting moves and renames via stable
/// file identity first and identical content as a fallback. Directory moves propagate to each
/// contained entry, so counts always describe real files/folders the user can verify.
pub fn diff_trees(old: &Tree, new: &Tree) -> (Vec<Change>, DiffSummary) {
    let mut changes = Vec::new();
    let mut removed: Vec<(String, TreeEntry)> = Vec::new();
    let mut added: Vec<(String, TreeEntry)> = Vec::new();

    for (path, old_entry) in &old.entries {
        if old_entry.kind == EntryKind::Directory {
            continue;
        }
        match new.entries.get(path) {
            Some(new_entry) => {
                if new_entry.kind == EntryKind::Directory {
                    removed.push((path.clone(), old_entry.clone()));
                    continue;
                }
                if !entries_same_content(old_entry, new_entry) {
                    if old_entry.kind == new_entry.kind {
                        changes.push(Change {
                            kind: ChangeKind::Modified,
                            path: path.clone(),
                            from_path: None,
                            size_before: Some(old_entry.size),
                            size_after: Some(new_entry.size),
                            is_dir: old_entry.kind.is_dir(),
                        });
                    } else {
                        removed.push((path.clone(), old_entry.clone()));
                        added.push((path.clone(), new_entry.clone()));
                    }
                }
            }
            None => removed.push((path.clone(), old_entry.clone())),
        }
    }
    for (path, entry) in &new.entries {
        if entry.kind == EntryKind::Directory {
            continue;
        }
        if !old.entries.contains_key(path) {
            let old_was_directory = old
                .entries
                .get(path)
                .is_some_and(|old_entry| old_entry.kind == EntryKind::Directory);
            if !old_was_directory {
                added.push((path.clone(), entry.clone()));
            }
        }
    }

    // Pass 1: stable platform identity matches even when content was edited while moving.
    let mut added_by_id: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, (_, entry)) in added.iter().enumerate() {
        if let Some(id) = &entry.file_id {
            added_by_id.entry(id.clone()).or_default().push(idx);
        }
    }
    let mut paired_added: HashSet<usize> = HashSet::new();
    let mut paired_removed: HashSet<usize> = HashSet::new();
    let mut renames: Vec<(usize, usize)> = Vec::new();
    for (old_idx, (_, old_entry)) in removed.iter().enumerate() {
        let Some(id) = &old_entry.file_id else {
            continue;
        };
        let Some(candidates) = added_by_id.get_mut(id) else {
            continue;
        };
        if let Some(new_idx) = candidates
            .iter()
            .copied()
            .find(|&idx| !paired_added.contains(&idx) && added[idx].1.kind == old_entry.kind)
        {
            paired_removed.insert(old_idx);
            paired_added.insert(new_idx);
            renames.push((old_idx, new_idx));
        }
    }

    // Pass 2: content equality for filesystems without stable ids (or copied/replaced files).
    let mut added_by_content: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, (_, entry)) in added.iter().enumerate() {
        if paired_added.contains(&idx) {
            continue;
        }
        if entry.kind == EntryKind::File && entry.blob.is_some() {
            added_by_content
                .entry(entry_identity(entry))
                .or_default()
                .push(idx);
        }
    }
    for (old_idx, (_, old_entry)) in removed.iter().enumerate() {
        if paired_removed.contains(&old_idx) || old_entry.kind != EntryKind::File {
            continue;
        }
        if old_entry.blob.is_none() {
            continue;
        }
        if let Some(candidates) = added_by_content.get_mut(&entry_identity(old_entry)) {
            if let Some(new_idx) = candidates
                .iter()
                .copied()
                .find(|&idx| !paired_added.contains(&idx))
            {
                paired_removed.insert(old_idx);
                paired_added.insert(new_idx);
                renames.push((old_idx, new_idx));
            }
        }
    }

    for &(old_idx, new_idx) in &renames {
        let (old_path, old_entry) = &removed[old_idx];
        let (new_path, new_entry) = &added[new_idx];
        changes.push(Change {
            kind: ChangeKind::Renamed,
            path: new_path.clone(),
            from_path: Some(old_path.clone()),
            size_before: Some(old_entry.size),
            size_after: Some(new_entry.size),
            is_dir: old_entry.kind.is_dir(),
        });
    }
    for (idx, (path, entry)) in removed.iter().enumerate() {
        if !paired_removed.contains(&idx) {
            changes.push(Change {
                kind: ChangeKind::Removed,
                path: path.clone(),
                from_path: None,
                size_before: Some(entry.size),
                size_after: None,
                is_dir: entry.kind.is_dir(),
            });
        }
    }
    for (idx, (path, entry)) in added.iter().enumerate() {
        if !paired_added.contains(&idx) {
            changes.push(Change {
                kind: ChangeKind::Added,
                path: path.clone(),
                from_path: None,
                size_before: None,
                size_after: Some(entry.size),
                is_dir: entry.kind.is_dir(),
            });
        }
    }

    changes.sort_by(|a, b| {
        a.right_path()
            .cmp(b.right_path())
            .then_with(|| a.left_path().cmp(b.left_path()))
            .then_with(|| change_rank(a.kind).cmp(&change_rank(b.kind)))
    });
    let summary = summarize(&changes);
    (changes, summary)
}

fn change_rank(kind: ChangeKind) -> u8 {
    match kind {
        ChangeKind::Modified => 0,
        ChangeKind::Renamed => 1,
        ChangeKind::Added => 2,
        ChangeKind::Removed => 3,
    }
}

pub fn summarize(changes: &[Change]) -> DiffSummary {
    let mut summary = DiffSummary::default();
    for change in changes {
        match change.kind {
            ChangeKind::Added => {
                summary.added = summary.added.saturating_add(1);
                summary.bytes_added = summary
                    .bytes_added
                    .saturating_add(change.size_after.unwrap_or(0));
            }
            ChangeKind::Removed => {
                summary.removed = summary.removed.saturating_add(1);
                summary.bytes_removed = summary
                    .bytes_removed
                    .saturating_add(change.size_before.unwrap_or(0));
            }
            ChangeKind::Modified => {
                summary.modified = summary.modified.saturating_add(1);
                let before = change.size_before.unwrap_or(0);
                let after = change.size_after.unwrap_or(0);
                summary.bytes_added = summary
                    .bytes_added
                    .saturating_add(after.saturating_sub(before));
                summary.bytes_removed = summary
                    .bytes_removed
                    .saturating_add(before.saturating_sub(after));
            }
            ChangeKind::Renamed => {
                summary.renamed = summary.renamed.saturating_add(1);
                summary.bytes_added = summary
                    .bytes_added
                    .saturating_add(change.size_after.unwrap_or(0));
                summary.bytes_removed = summary
                    .bytes_removed
                    .saturating_add(change.size_before.unwrap_or(0));
            }
        }
    }
    summary
}

pub fn collect_changes(old: &Tree, new: &Tree) -> (Vec<Change>, DiffSummary) {
    diff_trees(old, new)
}

/// Lists one folder from a saved manifest without touching the watched folder.
pub fn folder_preview(
    snapshot: SnapshotId,
    tree: &Tree,
    folder: &str,
) -> Result<FolderPreview, HistoryError> {
    let folder = normalize_rel_path(folder)?;
    if !folder.is_empty() {
        let Some(entry) = tree.entries.get(&folder) else {
            return Err(HistoryError::NotFound(format!(
                "folder is not present in this saved state: {folder}"
            )));
        };
        if entry.kind != EntryKind::Directory {
            return Err(HistoryError::Invalid(format!(
                "saved entry is not a folder: {folder}"
            )));
        }
    }

    let prefix = if folder.is_empty() {
        String::new()
    } else {
        format!("{folder}/")
    };
    let mut entries = Vec::new();
    for (path, entry) in &tree.entries {
        let Some(rest) = path.strip_prefix(&prefix) else {
            continue;
        };
        if rest.is_empty() || rest.contains('/') {
            continue;
        }
        entries.push(FolderEntry {
            name: rest.to_owned(),
            path: path.clone(),
            kind: entry.kind,
            is_dir: entry.kind.is_dir(),
            size: entry.size,
            modified_ms: entry.modified_ms,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut total_files = 0u64;
    let mut total_bytes = 0u64;
    for (path, entry) in &tree.entries {
        if !path.starts_with(&prefix) {
            continue;
        }
        if entry.kind == EntryKind::File {
            total_files = total_files.saturating_add(1);
            total_bytes = total_bytes.saturating_add(entry.size);
        }
    }
    Ok(FolderPreview {
        snapshot,
        folder,
        entries,
        total_files,
        total_bytes,
    })
}
