//! Step-journaled restore/merge application.
//!
//! Every mutation is a durable intent with an exact content/identity proof. Rollback operates
//! only on journaled objects that still match those proofs; it never deletes an arbitrary tree
//! derived from a target manifest. Unknown/new user files are therefore out of scope by design.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::faults::checkpoint;
use crate::tree::{hash_file_path, verify_blob_file, EntryKind, Tree, TreeEntry};
use crate::{HistoryError, RecoveryFile, RecoveryView, SnapshotId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum TxnKind {
    Restore,
    Merge,
}

impl TxnKind {
    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Restore => "restore",
            Self::Merge => "merge",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum TxnPhase {
    Prepared,
    Applying,
    RecoveryRequired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum OpState {
    Pending,
    Intent,
    Done,
    RolledBack,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct EntryProof {
    pub kind: EntryKind,
    pub size: u64,
    pub blob: Option<String>,
    pub file_id: Option<String>,
    pub modified_ms: i64,
    #[serde(default)]
    pub subtree_hash: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum TxnOpKind {
    BackupOriginal,
    CreateDir,
    WriteFile { blob: String, modified_ms: i64 },
    WriteSymlink { blob: String },
    SetMtime { modified_ms: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TxnOp {
    pub kind: TxnOpKind,
    pub path: String,
    pub state: OpState,
    pub before: Option<EntryProof>,
    pub after: Option<EntryProof>,
    pub actual_after: Option<EntryProof>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct TxnJournal {
    pub txn_id: String,
    pub kind: TxnKind,
    pub baseline_snapshot: SnapshotId,
    pub target_tree_hash: String,
    pub live_before_tree: String,
    pub backup_rel: String,
    pub phase: TxnPhase,
    pub ops: Vec<TxnOp>,
    pub created_ms: i64,
    #[serde(default)]
    pub last_primary_error: Option<String>,
    #[serde(default)]
    pub recovery_errors: Vec<String>,
    #[serde(default)]
    pub recovery_ambiguous: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RollbackResult {
    pub complete: bool,
    pub errors: Vec<String>,
    pub ambiguous: Vec<String>,
}

#[derive(Debug, Clone)]
enum UndoOutcome {
    RolledBack,
    Ambiguous(String),
    Failed(String),
}

fn depth(path: &str) -> usize {
    path.matches('/').count()
}

fn rel_has_ancestor(rel: &str, roots: &BTreeSet<String>) -> bool {
    let mut current = rel;
    while let Some((parent, _)) = current.rsplit_once('/') {
        if roots.contains(parent) {
            return true;
        }
        current = parent;
    }
    false
}

fn covered_by_roots(rel: &str, roots: &BTreeSet<String>) -> bool {
    roots.contains(rel) || rel_has_ancestor(rel, roots)
}

pub(crate) fn safe_join(root: &Path, rel: &str) -> Result<PathBuf, HistoryError> {
    if rel.is_empty() {
        return Err(HistoryError::Invalid("empty relative path".into()));
    }
    let candidate = Path::new(rel);
    if candidate.is_absolute() {
        return Err(HistoryError::Invalid(format!(
            "absolute path rejected: {rel}"
        )));
    }
    for component in candidate.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(HistoryError::Invalid(format!(
                "unsafe relative path: {rel}"
            )));
        }
    }
    Ok(root.join(candidate))
}

pub(crate) fn backup_root(data_dir: &Path, journal: &TxnJournal) -> PathBuf {
    data_dir.join(&journal.backup_rel)
}

fn mtime_ms(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .map(|time| match time.duration_since(UNIX_EPOCH) {
            Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
            Err(err) => -i64::try_from(err.duration().as_millis()).unwrap_or(i64::MAX),
        })
        .unwrap_or_default()
}

fn identity_at(path: &Path, meta: &fs::Metadata) -> Option<String> {
    #[cfg(windows)]
    {
        let _ = meta;
        os_win::query_path_file_identity_sync(path)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = path;
        Some(format!("{}:{}", meta.dev(), meta.ino()))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = (path, meta);
        None
    }
}

fn is_reparse(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        let _ = meta;
        meta.file_type().is_symlink()
    }
}

fn kind_of(meta: &fs::Metadata) -> EntryKind {
    if meta.file_type().is_symlink() || is_reparse(meta) {
        EntryKind::Symlink
    } else if meta.is_dir() {
        EntryKind::Directory
    } else {
        EntryKind::File
    }
}

fn hash_link_target(path: &Path) -> Result<(String, u64), HistoryError> {
    let target = fs::read_link(path)?;
    let bytes = target.to_string_lossy().as_bytes().to_vec();
    Ok((crate::tree::sha256_hex(&bytes), bytes.len() as u64))
}

fn subtree_content_hash(tree: &Tree, prefix: &str) -> Result<String, HistoryError> {
    let marker = format!("{prefix}/");
    let mut selected: BTreeMap<&str, (u8, u64, &str)> = BTreeMap::new();
    for (path, entry) in &tree.entries {
        let Some(relative) = path.strip_prefix(&marker) else {
            continue;
        };
        selected.insert(
            relative,
            (
                match entry.kind {
                    EntryKind::File => 0,
                    EntryKind::Directory => 1,
                    EntryKind::Symlink => 2,
                },
                entry.size,
                entry.blob.as_deref().unwrap_or(""),
            ),
        );
    }
    let bytes = serde_json::to_vec(&selected)?;
    Ok(crate::tree::sha256_hex(&bytes))
}

fn collect_directory_contents(
    dir: &Path,
    prefix: &str,
    out: &mut BTreeMap<String, (u8, u64, String)>,
) -> Result<(), HistoryError> {
    for child in fs::read_dir(dir)? {
        let child = child?;
        let name = child.file_name().to_string_lossy().into_owned();
        let rel = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let path = child.path();
        let meta = fs::symlink_metadata(&path)?;
        let kind = kind_of(&meta);
        match kind {
            EntryKind::Directory => {
                out.insert(rel.clone(), (1, 0, String::new()));
                collect_directory_contents(&path, &rel, out)?;
            }
            EntryKind::File => {
                let (blob, size) = hash_file_path(&path)?;
                out.insert(rel, (0, size, blob));
            }
            EntryKind::Symlink => {
                let Ok(target) = fs::read_link(&path) else {
                    return Err(HistoryError::UnsupportedFidelity(format!(
                        "reparse point inside a transaction directory cannot be hashed: {}",
                        path.display()
                    )));
                };
                let bytes = target.to_string_lossy().as_bytes().to_vec();
                let hash = crate::tree::sha256_hex(&bytes);
                out.insert(rel, (2, bytes.len() as u64, hash));
            }
        }
    }
    Ok(())
}

fn directory_content_hash(dir: &Path) -> Result<String, HistoryError> {
    let mut out = BTreeMap::new();
    collect_directory_contents(dir, "", &mut out)?;
    Ok(crate::tree::sha256_hex(&serde_json::to_vec(&out)?))
}

fn proof_from_manifest(
    tree: &Tree,
    path: &str,
    entry: &TreeEntry,
) -> Result<EntryProof, HistoryError> {
    if entry.kind == EntryKind::Directory {
        return Ok(EntryProof {
            kind: entry.kind,
            size: 0,
            blob: None,
            file_id: entry.file_id.clone(),
            modified_ms: 0,
            subtree_hash: Some(subtree_content_hash(tree, path)?),
        });
    }
    let blob = entry.blob.clone().ok_or_else(|| {
        HistoryError::Corrupt(format!("manifest entry has no content address: {path}"))
    })?;
    Ok(EntryProof {
        kind: entry.kind,
        size: entry.size,
        blob: Some(blob),
        file_id: entry.file_id.clone(),
        modified_ms: entry.modified_ms,
        subtree_hash: None,
    })
}

fn current_proof(path: &Path) -> Result<EntryProof, HistoryError> {
    let meta = fs::symlink_metadata(path)?;
    let kind = kind_of(&meta);
    let file_id = identity_at(path, &meta);
    match kind {
        EntryKind::Directory => Ok(EntryProof {
            kind,
            size: 0,
            blob: None,
            file_id,
            modified_ms: 0,
            subtree_hash: Some(directory_content_hash(path)?),
        }),
        EntryKind::File => {
            let (blob, size) = hash_file_path(path)?;
            Ok(EntryProof {
                kind,
                size,
                blob: Some(blob),
                file_id,
                modified_ms: mtime_ms(&meta),
                subtree_hash: None,
            })
        }
        EntryKind::Symlink => {
            let (blob, size) = hash_link_target(path)?;
            Ok(EntryProof {
                kind,
                size,
                blob: Some(blob),
                file_id,
                modified_ms: 0,
                subtree_hash: None,
            })
        }
    }
}

fn path_matches_proof(
    path: &Path,
    proof: &EntryProof,
    require_identity: bool,
) -> Result<bool, HistoryError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(HistoryError::Io(err)),
    };
    let kind = kind_of(&meta);
    if kind != proof.kind {
        return Ok(false);
    }
    if require_identity {
        if let Some(expected_id) = &proof.file_id {
            if identity_at(path, &meta).as_deref() != Some(expected_id.as_str()) {
                return Ok(false);
            }
        }
    }
    match kind {
        EntryKind::Directory => {
            if let Some(expected) = &proof.subtree_hash {
                if directory_content_hash(path)? != *expected {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        EntryKind::File => {
            let (actual, size) = hash_file_path(path)?;
            Ok(proof.blob.as_deref() == Some(actual.as_str()) && proof.size == size)
        }
        EntryKind::Symlink => {
            let Ok((actual, size)) = hash_link_target(path) else {
                return Ok(false);
            };
            Ok(proof.blob.as_deref() == Some(actual.as_str()) && proof.size == size)
        }
    }
}

/// Builds a minimal, ordered operation journal from a strict live scan and a target manifest.
pub(crate) fn build_journal(
    txn_id: &str,
    kind: TxnKind,
    baseline_snapshot: SnapshotId,
    live: &Tree,
    target: &Tree,
    created_ms: i64,
) -> Result<TxnJournal, HistoryError> {
    let mut roots: BTreeSet<String> = BTreeSet::new();
    let mut ops: Vec<TxnOp> = Vec::new();
    let mut live_entries: Vec<(&String, &TreeEntry)> = live.entries.iter().collect();
    live_entries.sort_by(|a, b| depth(a.0).cmp(&depth(b.0)).then_with(|| a.0.cmp(b.0)));
    for (path, old) in live_entries {
        if rel_has_ancestor(path, &roots) {
            continue;
        }
        let backup = match target.entries.get(path) {
            None => true,
            Some(new) => {
                old.kind != new.kind
                    || (old.kind != EntryKind::Directory && !crate::entries_same_content(old, new))
            }
        };
        if backup {
            roots.insert(path.clone());
            ops.push(TxnOp {
                kind: TxnOpKind::BackupOriginal,
                path: path.clone(),
                state: OpState::Pending,
                before: Some(proof_from_manifest(live, path, old)?),
                after: None,
                actual_after: None,
            });
        }
    }

    let mut target_dirs: Vec<(&String, &TreeEntry)> = target
        .entries
        .iter()
        .filter(|(_, entry)| entry.kind == EntryKind::Directory)
        .collect();
    target_dirs.sort_by(|a, b| depth(a.0).cmp(&depth(b.0)).then_with(|| a.0.cmp(b.0)));
    for (path, _) in target_dirs {
        let exists_as_dir = live
            .entries
            .get(path)
            .is_some_and(|entry| entry.kind == EntryKind::Directory);
        if covered_by_roots(path, &roots) || !exists_as_dir {
            ops.push(TxnOp {
                kind: TxnOpKind::CreateDir,
                path: path.clone(),
                state: OpState::Pending,
                before: None,
                after: None,
                actual_after: None,
            });
        }
    }

    let mut target_entries: Vec<(&String, &TreeEntry)> = target
        .entries
        .iter()
        .filter(|(_, entry)| entry.kind != EntryKind::Directory)
        .collect();
    target_entries.sort_by(|a, b| a.0.cmp(b.0));
    for (path, new) in target_entries {
        let live_same = live
            .entries
            .get(path)
            .is_some_and(|old| old.kind == new.kind && crate::entries_same_content(old, new));
        if live_same && !covered_by_roots(path, &roots) {
            let old = &live.entries[path];
            if new.kind == EntryKind::File && old.modified_ms != new.modified_ms {
                ops.push(TxnOp {
                    kind: TxnOpKind::SetMtime {
                        modified_ms: new.modified_ms,
                    },
                    path: path.clone(),
                    state: OpState::Pending,
                    before: Some(proof_from_manifest(live, path, old)?),
                    after: Some(proof_from_manifest(target, path, new)?),
                    actual_after: None,
                });
            }
            continue;
        }
        let after = proof_from_manifest(target, path, new)?;
        let blob = new.blob.clone().ok_or_else(|| {
            HistoryError::Corrupt(format!("target entry has no content address: {path}"))
        })?;
        let kind = match new.kind {
            EntryKind::File => TxnOpKind::WriteFile {
                blob,
                modified_ms: new.modified_ms,
            },
            EntryKind::Symlink => TxnOpKind::WriteSymlink { blob },
            EntryKind::Directory => continue,
        };
        ops.push(TxnOp {
            kind,
            path: path.clone(),
            state: OpState::Pending,
            before: None,
            after: Some(after),
            actual_after: None,
        });
    }

    Ok(TxnJournal {
        txn_id: txn_id.to_owned(),
        kind,
        baseline_snapshot,
        target_tree_hash: crate::tree::tree_hash(target)?,
        live_before_tree: crate::tree::tree_hash(live)?,
        backup_rel: format!("recovery/{txn_id}/backup"),
        phase: TxnPhase::Prepared,
        ops,
        created_ms,
        last_primary_error: None,
        recovery_errors: Vec::new(),
        recovery_ambiguous: Vec::new(),
    })
}

fn move_path(src: &Path, dst: &Path) -> io::Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let forced_cross = crate::faults::cross_volume_forced();
    if !forced_cross {
        match fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            Err(err) if err.raw_os_error() != Some(17) => return Err(err),
            Err(_) => {}
        }
    }
    let parent = dst.parent().unwrap_or_else(|| Path::new("."));
    let partial = parent.join(format!(".foliotrail-move-{}.part", uuid::Uuid::new_v4()));
    copy_for_move(src, &partial)?;
    if let Err(err) = checkpoint(&format!("move.cross_volume.after_copy:{}", dst.display())) {
        let _ = remove_any(&partial);
        return Err(io::Error::other(err.to_string()));
    }
    if let Err(err) = remove_any(src) {
        let _ = remove_any(&partial);
        return Err(err);
    }
    if let Err(err) = fs::rename(&partial, dst) {
        let _ = remove_any(&partial);
        return Err(err);
    }
    Ok(())
}

fn copy_for_move(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(src)?;
    if meta.is_dir() && !kind_of(&meta).eq(&EntryKind::Symlink) {
        fs::create_dir_all(dst)?;
        for child in fs::read_dir(src)? {
            let child = child?;
            copy_for_move(&child.path(), &dst.join(child.file_name()))?;
        }
        Ok(())
    } else if kind_of(&meta) == EntryKind::Symlink {
        let target = fs::read_link(src)?;
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, dst)
        }
        #[cfg(not(unix))]
        {
            let _ = target;
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "cross-volume symlink backup is not supported",
            ))
        }
    } else {
        fs::copy(src, dst)?;
        if let Ok(modified) = meta.modified() {
            if let Ok(file) = fs::OpenOptions::new().write(true).open(dst) {
                let _ = file.set_modified(modified);
            }
        }
        Ok(())
    }
}

fn remove_any(path: &Path) -> io::Result<()> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    if meta.is_dir() && !meta.file_type().is_symlink() && !is_reparse(&meta) {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

fn remove_owned_file(path: &Path) -> io::Result<()> {
    fs::remove_file(path)
}

pub(crate) fn materialize_file_verified(
    source: &Path,
    expected_blob: &str,
    dst: &Path,
    modified_ms: i64,
) -> Result<(), HistoryError> {
    let parent = dst
        .parent()
        .ok_or_else(|| HistoryError::Invalid("destination has no parent".into()))?;
    fs::create_dir_all(parent)?;
    let tmp = parent.join(format!(".foliotrail-history-{}.part", uuid::Uuid::new_v4()));
    let result = (|| -> Result<(), HistoryError> {
        let mut src = fs::File::open(source)?;
        let mut out = fs::File::create(&tmp)?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 128 * 1024];
        loop {
            let read = src.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            out.write_all(&buffer[..read])?;
        }
        out.sync_all()?;
        drop(out);
        if format!("{:x}", hasher.finalize()) != expected_blob {
            return Err(HistoryError::Corrupt(format!(
                "content object changed while restoring: {expected_blob}"
            )));
        }
        checkpoint(&format!("write.after_copy:{}", dst.display()))?;
        let file = fs::OpenOptions::new().write(true).open(&tmp)?;
        let time = if modified_ms >= 0 {
            UNIX_EPOCH + Duration::from_millis(modified_ms as u64)
        } else {
            UNIX_EPOCH
        };
        file.set_modified(time)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, dst)?;
        let (actual, _) = hash_file_path(dst)?;
        if actual != expected_blob {
            return Err(HistoryError::Corrupt(format!(
                "written file failed SHA-256 verification: {}",
                dst.display()
            )));
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

pub(crate) fn materialize_symlink_verified(
    objects_dir: &Path,
    blob: &str,
    dst: &Path,
) -> Result<(), HistoryError> {
    let parent = dst
        .parent()
        .ok_or_else(|| HistoryError::Invalid("symlink destination has no parent".into()))?;
    fs::create_dir_all(parent)?;
    let blob_path = verify_blob_file(objects_dir, blob)?;
    let target = fs::read_to_string(blob_path)?;
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_file(target, dst)?;
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, dst)?;
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = target;
        return Err(HistoryError::Invalid(
            "symlinks are not supported on this platform".into(),
        ));
    }
    let actual = fs::read_link(dst)?;
    let bytes = actual.to_string_lossy().as_bytes().to_vec();
    if crate::tree::sha256_hex(&bytes) != blob {
        return Err(HistoryError::Corrupt(format!(
            "symlink failed verification after restore: {}",
            dst.display()
        )));
    }
    Ok(())
}

fn execute_op(
    op: &TxnOp,
    root: &Path,
    backup: &Path,
    objects_dir: &Path,
) -> Result<Option<EntryProof>, HistoryError> {
    let path = &op.path;
    match &op.kind {
        TxnOpKind::BackupOriginal => {
            let before = op
                .before
                .as_ref()
                .ok_or_else(|| HistoryError::Corrupt("backup intent missing proof".into()))?;
            let src = safe_join(root, path)?;
            if !path_matches_proof(&src, before, true)? {
                return Err(HistoryError::StalePlan(format!(
                    "original changed before it could be backed up: {path}"
                )));
            }
            let dst = backup.join(path);
            if fs::symlink_metadata(&dst).is_ok() {
                return Err(HistoryError::Corrupt(format!(
                    "backup destination already exists: {path}"
                )));
            }
            checkpoint(&format!("backup.before_move:{path}"))?;
            move_path(&src, &dst)?;
            checkpoint(&format!("backup.after_move:{path}"))?;
            if !path_matches_proof(&dst, before, false)? {
                return Err(HistoryError::Corrupt(format!(
                    "backup copy failed integrity verification: {path}"
                )));
            }
            Ok(None)
        }
        TxnOpKind::CreateDir => {
            let dst = safe_join(root, path)?;
            if fs::symlink_metadata(&dst).is_ok() {
                return Err(HistoryError::StalePlan(format!(
                    "a path appeared where a new folder was planned: {path}"
                )));
            }
            let parent = dst
                .parent()
                .ok_or_else(|| HistoryError::Invalid("directory has no parent".into()))?;
            if !parent.is_dir() {
                return Err(HistoryError::Corrupt(format!(
                    "parent folder is missing before creating {path}"
                )));
            }
            fs::create_dir(&dst)?;
            checkpoint(&format!("create_dir.after_create:{path}"))?;
            Ok(None)
        }
        TxnOpKind::WriteFile { blob, modified_ms } => {
            let expected = op
                .after
                .as_ref()
                .ok_or_else(|| HistoryError::Corrupt("write intent missing proof".into()))?;
            let dst = safe_join(root, path)?;
            if fs::symlink_metadata(&dst).is_ok() {
                return Err(HistoryError::StalePlan(format!(
                    "a path appeared where a restored file was planned: {path}"
                )));
            }
            let source = verify_blob_file(objects_dir, blob)?;
            checkpoint(&format!("write.before_materialize:{path}"))?;
            materialize_file_verified(&source, blob, &dst, *modified_ms)?;
            checkpoint(&format!("write.after_materialize:{path}"))?;
            let actual = current_proof(&dst)?;
            if actual.kind != expected.kind
                || actual.size != expected.size
                || actual.blob != expected.blob
            {
                return Err(HistoryError::Corrupt(format!(
                    "materialized file does not match its manifest entry: {path}"
                )));
            }
            Ok(Some(actual))
        }
        TxnOpKind::WriteSymlink { blob } => {
            let expected = op
                .after
                .as_ref()
                .ok_or_else(|| HistoryError::Corrupt("symlink intent missing proof".into()))?;
            let dst = safe_join(root, path)?;
            if fs::symlink_metadata(&dst).is_ok() {
                return Err(HistoryError::StalePlan(format!(
                    "a path appeared where a restored link was planned: {path}"
                )));
            }
            checkpoint(&format!("write.before_materialize:{path}"))?;
            materialize_symlink_verified(objects_dir, blob, &dst)?;
            let actual = current_proof(&dst)?;
            if actual.kind != expected.kind
                || actual.size != expected.size
                || actual.blob != expected.blob
            {
                return Err(HistoryError::Corrupt(format!(
                    "materialized link does not match its manifest entry: {path}"
                )));
            }
            Ok(Some(actual))
        }
        TxnOpKind::SetMtime { modified_ms } => {
            let before = op
                .before
                .as_ref()
                .ok_or_else(|| HistoryError::Corrupt("timestamp intent missing proof".into()))?;
            let dst = safe_join(root, path)?;
            if !path_matches_proof(&dst, before, true)? {
                return Err(HistoryError::StalePlan(format!(
                    "file changed before timestamp restore: {path}"
                )));
            }
            let file = fs::OpenOptions::new().write(true).open(&dst)?;
            let time = if *modified_ms >= 0 {
                UNIX_EPOCH + Duration::from_millis(*modified_ms as u64)
            } else {
                UNIX_EPOCH
            };
            file.set_modified(time)?;
            let actual = current_proof(&dst)?;
            Ok(Some(actual))
        }
    }
}

pub(crate) fn apply_journal(
    journal: &mut TxnJournal,
    root: &Path,
    data_dir: &Path,
    objects_dir: &Path,
    persist: &mut dyn FnMut(&TxnJournal) -> Result<(), HistoryError>,
) -> Result<(), HistoryError> {
    let backup = backup_root(data_dir, journal);
    fs::create_dir_all(&backup)?;
    checkpoint("apply.before_phase")?;
    journal.phase = TxnPhase::Applying;
    persist(journal)?;
    for index in 0..journal.ops.len() {
        checkpoint("apply.before_intent")?;
        journal.ops[index].state = OpState::Intent;
        persist(journal)?;
        let path = journal.ops[index].path.clone();
        checkpoint(&format!("apply.before_op:{path}"))?;
        let outcome = execute_op(&journal.ops[index], root, &backup, objects_dir);
        match outcome {
            Ok(actual) => {
                checkpoint(&format!("apply.after_op_before_done:{path}"))?;
                journal.ops[index].actual_after = actual;
                journal.ops[index].state = OpState::Done;
                persist(journal)?;
                checkpoint(&format!("apply.after_op:{path}"))?;
            }
            Err(err) => {
                return Err(err);
            }
        }
    }
    checkpoint("apply.after_all_ops")?;
    Ok(())
}

fn undo_write(op: &TxnOp, root: &Path, backup_kind: &str) -> UndoOutcome {
    let Some(expected) = op.actual_after.as_ref().or(op.after.as_ref()) else {
        return UndoOutcome::Failed(format!("{} write op has no proof", backup_kind));
    };
    let Ok(dst) = safe_join(root, &op.path) else {
        return UndoOutcome::Failed(format!("unsafe path in journal: {}", op.path));
    };
    let meta = match fs::symlink_metadata(&dst) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return UndoOutcome::RolledBack,
        Err(err) => return UndoOutcome::Failed(format!("{}: {err}", op.path)),
    };
    if kind_of(&meta) == EntryKind::Directory {
        return UndoOutcome::Ambiguous(format!(
            "kept a folder that replaced transaction file: {}",
            op.path
        ));
    }
    match path_matches_proof(&dst, expected, op.actual_after.is_some()) {
        Ok(true) => match remove_owned_file(&dst) {
            Ok(()) => UndoOutcome::RolledBack,
            Err(err) => UndoOutcome::Failed(format!("remove {}: {err}", op.path)),
        },
        Ok(false) => UndoOutcome::Ambiguous(format!(
            "kept file changed after transaction intent: {}",
            op.path
        )),
        Err(err) => UndoOutcome::Failed(format!("verify {}: {err}", op.path)),
    }
}

fn undo_create_dir(op: &TxnOp, root: &Path) -> UndoOutcome {
    let Ok(dst) = safe_join(root, &op.path) else {
        return UndoOutcome::Failed(format!("unsafe path in journal: {}", op.path));
    };
    match fs::symlink_metadata(&dst) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => UndoOutcome::RolledBack,
        Err(err) => UndoOutcome::Failed(format!("{}: {err}", op.path)),
        Ok(meta) => {
            if !meta.is_dir() || kind_of(&meta) != EntryKind::Directory {
                return UndoOutcome::Ambiguous(format!(
                    "kept a non-folder placed at transaction directory: {}",
                    op.path
                ));
            }
            match fs::remove_dir(&dst) {
                Ok(()) => UndoOutcome::RolledBack,
                Err(_err)
                    if fs::read_dir(&dst)
                        .ok()
                        .and_then(|mut entries| entries.next())
                        .is_some() =>
                {
                    UndoOutcome::Ambiguous(format!(
                        "kept folder with new contents after crash: {}",
                        op.path
                    ))
                }
                Err(err) => UndoOutcome::Failed(format!("remove folder {}: {err}", op.path)),
            }
        }
    }
}

fn undo_set_mtime(op: &TxnOp, root: &Path) -> UndoOutcome {
    let Some(before) = op.before.as_ref() else {
        return UndoOutcome::Failed("timestamp op missing original proof".into());
    };
    let Ok(dst) = safe_join(root, &op.path) else {
        return UndoOutcome::Failed(format!("unsafe path in journal: {}", op.path));
    };
    match path_matches_proof(&dst, before, true) {
        Ok(true) => {
            let time = if before.modified_ms >= 0 {
                UNIX_EPOCH + Duration::from_millis(before.modified_ms as u64)
            } else {
                UNIX_EPOCH
            };
            match fs::OpenOptions::new()
                .write(true)
                .open(&dst)
                .and_then(|file| file.set_modified(time))
            {
                Ok(()) => UndoOutcome::RolledBack,
                Err(err) => UndoOutcome::Failed(format!("restore timestamp {}: {err}", op.path)),
            }
        }
        Ok(false) => UndoOutcome::Ambiguous(format!(
            "kept file whose contents changed after timestamp intent: {}",
            op.path
        )),
        Err(err) => UndoOutcome::Failed(format!("verify {}: {err}", op.path)),
    }
}

fn undo_backup_original(op: &TxnOp, root: &Path, backup: &Path) -> UndoOutcome {
    let Some(before) = op.before.as_ref() else {
        return UndoOutcome::Failed("backup op missing original proof".into());
    };
    let Ok(dst) = safe_join(root, &op.path) else {
        return UndoOutcome::Failed(format!("unsafe path in journal: {}", op.path));
    };
    let backup_path = backup.join(&op.path);
    let dst_exists = fs::symlink_metadata(&dst).is_ok();
    let backup_exists = fs::symlink_metadata(&backup_path).is_ok();
    if dst_exists {
        return match path_matches_proof(&dst, before, true) {
            Ok(true) => UndoOutcome::RolledBack,
            Ok(false) => UndoOutcome::Ambiguous(format!(
                "original path contains newer or changed data; kept it and its backup: {}",
                op.path
            )),
            Err(err) => UndoOutcome::Failed(format!("verify {}: {err}", op.path)),
        };
    }
    if !backup_exists {
        return UndoOutcome::Failed(format!("both original and backup are missing: {}", op.path));
    }
    match path_matches_proof(&backup_path, before, false) {
        Ok(true) => {}
        Ok(false) => {
            return UndoOutcome::Ambiguous(format!(
                "backup is incomplete or altered; left in place for manual recovery: {}",
                op.path
            ));
        }
        Err(err) => {
            return UndoOutcome::Failed(format!("verify backup {}: {err}", op.path));
        }
    }
    if let Some(parent) = dst.parent() {
        if let Err(err) = fs::create_dir_all(parent) {
            return UndoOutcome::Failed(format!("recreate parent of {}: {err}", op.path));
        }
    }
    if let Err(err) = checkpoint(&format!("rollback.restore_backup:{}", op.path)) {
        return UndoOutcome::Failed(format!("restore {}: {err}", op.path));
    }
    match move_path(&backup_path, &dst) {
        Ok(()) => match path_matches_proof(&dst, before, false) {
            Ok(true) => UndoOutcome::RolledBack,
            Ok(false) => UndoOutcome::Failed(format!(
                "restored original failed verification: {}",
                op.path
            )),
            Err(err) => UndoOutcome::Failed(format!("verify restored {}: {err}", op.path)),
        },
        Err(err) => UndoOutcome::Failed(format!("restore backup {}: {err}", op.path)),
    }
}

pub(crate) fn rollback_journal(
    journal: &mut TxnJournal,
    root: &Path,
    data_dir: &Path,
    persist: &mut dyn FnMut(&TxnJournal) -> Result<(), HistoryError>,
) -> RollbackResult {
    let backup = backup_root(data_dir, journal);
    let mut result = RollbackResult::default();
    for index in (0..journal.ops.len()).rev() {
        if journal.ops[index].state == OpState::Pending {
            journal.ops[index].state = OpState::RolledBack;
            if let Err(err) = persist(journal) {
                result.errors.push(format!("persist rollback state: {err}"));
            }
            continue;
        }
        if journal.ops[index].state == OpState::RolledBack {
            continue;
        }
        let path = journal.ops[index].path.clone();
        if let Err(err) = checkpoint(&format!("rollback.before_op:{path}")) {
            result.errors.push(format!("rollback {path}: {err}"));
            continue;
        }
        let outcome = match &journal.ops[index].kind {
            TxnOpKind::WriteFile { .. } | TxnOpKind::WriteSymlink { .. } => {
                undo_write(&journal.ops[index], root, &path)
            }
            TxnOpKind::CreateDir => undo_create_dir(&journal.ops[index], root),
            TxnOpKind::SetMtime { .. } => undo_set_mtime(&journal.ops[index], root),
            TxnOpKind::BackupOriginal => undo_backup_original(&journal.ops[index], root, &backup),
        };
        match outcome {
            UndoOutcome::RolledBack => {
                journal.ops[index].state = OpState::RolledBack;
                journal.ops[index].actual_after = None;
                if let Err(err) = persist(journal) {
                    result.errors.push(format!("persist rollback state: {err}"));
                }
                if let Err(err) = checkpoint(&format!("rollback.after_op:{path}")) {
                    result.errors.push(format!("rollback {path}: {err}"));
                }
            }
            UndoOutcome::Ambiguous(reason) => {
                result.ambiguous.push(reason);
            }
            UndoOutcome::Failed(reason) => {
                result.errors.push(reason);
            }
        }
    }
    result.complete = result.errors.is_empty() && result.ambiguous.is_empty();
    result
}

pub(crate) fn recovery_view(
    journal: &TxnJournal,
    root: &Path,
    data_dir: &Path,
    changes: Vec<crate::Change>,
) -> RecoveryView {
    let backup = backup_root(data_dir, journal);
    let backup_dir = backup.to_string_lossy().into_owned();
    let mut retained = Vec::new();
    for op in &journal.ops {
        if !matches!(op.kind, TxnOpKind::BackupOriginal) || op.before.is_none() {
            continue;
        }
        let backup_path = backup.join(&op.path);
        let backup_available = fs::symlink_metadata(&backup_path).is_ok();
        let current_present =
            safe_join(root, &op.path).is_ok_and(|dst| fs::symlink_metadata(dst).is_ok());
        let state = match (current_present, backup_available) {
            (true, false) => "restored",
            (false, true) => "backed_up",
            (true, true) => "ambiguous",
            (false, false) => "missing",
        };
        retained.push(RecoveryFile {
            path: op.path.clone(),
            state: state.to_owned(),
            backup_available,
            current_present,
        });
    }
    RecoveryView {
        transaction_id: journal.txn_id.clone(),
        kind: journal.kind.label().to_owned(),
        phase: match journal.phase {
            TxnPhase::Prepared => "prepared",
            TxnPhase::Applying => "applying",
            TxnPhase::RecoveryRequired => "recovery_required",
        }
        .to_owned(),
        baseline_snapshot: journal.baseline_snapshot.0,
        backup_dir,
        changes,
        retained,
        ambiguous: journal.recovery_ambiguous.clone(),
        errors: journal.recovery_errors.clone(),
    }
}
