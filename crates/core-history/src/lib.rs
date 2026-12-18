#![forbid(unsafe_code)]

//! File history for FolioTrail: a content-addressed, incrementally deduplicated DAG.
//!
//! The engine deliberately exposes user-level concepts instead of Git vocabulary:
//! snapshots are “保存记录 / 还原点”, branches are “另一种方案”, a checkout preview is a
//! read-only folder preview, and restoring always creates an automatic pre-restore point.
//!
//! Invariants:
//! - A preview never writes into the watched folder.
//! - Unchanged files reuse their parent manifest entry, and identical content is stored once.
//! - Restore plans are produced before any write; apply is rollback-protected and journaled.
//! - Every applied restore records `auto_point` so the restore itself can be undone.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use thiserror::Error;

mod faults;
mod store;
mod transaction;
pub mod tree;
pub use store::{HistoryStore, RecordOptions, RecordOutcome};
pub use tree::{
    collect_changes, diff_trees, entries_same_content, folder_preview, tree_hash,
    trees_content_equal, EntryKind, SkippedEntry, Tree, TreeEntry,
};

/// Stable identifier of one saved record in the history DAG.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SnapshotId(pub u64);

/// Stable identifier of a user-visible plan / branch pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BranchId(pub u64);

/// What created a saved record. Presentation maps these to ordinary-language labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotKind {
    Initial,
    Change,
    RestorePoint,
    Restore,
    AutoRestorePoint,
    Merge,
}

/// A saved state in the DAG. `parents` is empty for the initial state, has two entries for a
/// merge, and one entry otherwise. Restoring from an older state starts a new branch from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub id: SnapshotId,
    #[serde(default)]
    pub parents: Vec<SnapshotId>,
    pub tree: String,
    pub created_ms: i64,
    #[serde(default)]
    pub title: String,
    /// User-kept point: GC treats it as a root even if its plan is deleted.
    #[serde(default)]
    pub pinned: bool,
    pub kind: SnapshotKind,
    #[serde(default)]
    pub restored_from: Option<SnapshotId>,
    #[serde(default)]
    pub auto_point: Option<SnapshotId>,
    #[serde(default)]
    pub merged_from: Option<SnapshotId>,
    #[serde(default)]
    pub stats: DiffSummary,
}

/// Machine-friendly change counts used to build localized, ordinary-language summaries.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffSummary {
    pub added: u32,
    pub removed: u32,
    pub modified: u32,
    pub renamed: u32,
    pub bytes_added: u64,
    pub bytes_removed: u64,
}

impl DiffSummary {
    pub fn total(self) -> u32 {
        self.added
            .saturating_add(self.removed)
            .saturating_add(self.modified)
            .saturating_add(self.renamed)
    }

    pub fn is_empty(self) -> bool {
        self.total() == 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    Added,
    Removed,
    Modified,
    Renamed,
}

/// One entry-level change between two saved folder states (`old` → `new`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub kind: ChangeKind,
    /// New path for added/modified/renamed entries, old path for removed entries.
    pub path: String,
    pub from_path: Option<String>,
    pub size_before: Option<u64>,
    pub size_after: Option<u64>,
    pub is_dir: bool,
}

impl Change {
    /// The path to display on the "left" side when comparing the two states.
    pub fn left_path(&self) -> &str {
        self.from_path.as_deref().unwrap_or(&self.path)
    }

    /// The path to display on the "right" side when comparing the two states.
    pub fn right_path(&self) -> &str {
        &self.path
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BranchKind {
    Main,
    Alternative,
    Manual,
}

/// A branch pointer ("current plan" or "another plan").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branch {
    pub id: BranchId,
    /// Empty for automatically named branches; the UI localizes by `kind`.
    pub name: String,
    pub kind: BranchKind,
    pub tip: SnapshotId,
    pub created_ms: i64,
}

/// A read-only folder view for one saved state. No filesystem materialization is performed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderEntry {
    pub name: String,
    pub path: String,
    pub kind: EntryKind,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderPreview {
    pub snapshot: SnapshotId,
    /// Empty string is the watched folder root; otherwise a `/`-separated relative path.
    pub folder: String,
    pub entries: Vec<FolderEntry>,
    pub total_files: u64,
    pub total_bytes: u64,
}

/// Preview of everything a restore would change. Produced before any destructive write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestorePlan {
    /// Single-use token bound to this exact preview; execution requires it.
    pub plan_token: String,
    pub target: SnapshotId,
    pub target_tree: String,
    /// Hash of the tree the restore will actually produce (the target tree for whole-folder
    /// restores, or the live tree with only the selected paths projected from the target).
    pub planned_tree_hash: String,
    pub target_kind: SnapshotKind,
    pub target_created_ms: i64,
    pub current_tip: SnapshotId,
    pub current_branch: BranchId,
    pub changes: Vec<Change>,
    pub summary: DiffSummary,
    pub unchanged: usize,
    pub target_file_count: usize,
    pub target_bytes: u64,
    /// Strict content+identity fingerprint of the disk state this preview was computed against.
    pub live_tree_hash: String,
    pub scope: RestoreScope,
    pub created_ms: i64,
    pub required_bytes: u64,
    pub available_bytes: Option<u64>,
    pub backup_dir: String,
    pub unknown_paths: Vec<SkippedEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreScope {
    WholeFolder,
    /// One or more exact file/symlink paths; no other live file is written or removed.
    Selected(Vec<String>),
}

impl RestorePlan {
    pub fn is_noop(&self) -> bool {
        self.summary.is_empty()
    }
}

/// Result of a completed restore. `undo_point` is the automatic pre-restore snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreOutcome {
    pub snapshot: Snapshot,
    pub undo_point: Snapshot,
    pub branch: Branch,
    pub restored_from: SnapshotId,
    pub changes: DiffSummary,
}

/// Result of writing one saved state to a new folder without replacing any live file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveAsOutcome {
    pub target: SnapshotId,
    pub destination: String,
    pub files: usize,
    pub bytes: u64,
    pub tree_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergePolicy {
    /// Refuse to write when both plans changed the same file differently.
    RequireClean,
    /// For conflicting files, keep the current plan's version.
    PreferCurrent,
    /// For conflicting files, take the other plan's version.
    PreferOther,
}

/// One file changed differently on both sides since the common saved state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeConflict {
    pub path: String,
    pub base_blob: Option<String>,
    pub current_blob: Option<String>,
    pub other_blob: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergePlan {
    pub plan_token: String,
    pub current_branch: BranchId,
    pub current: SnapshotId,
    pub other: SnapshotId,
    pub base: Option<SnapshotId>,
    pub conflicts: Vec<MergeConflict>,
    /// Predicted changes from current → merged result with conflicts kept on the current side.
    pub changes: Vec<Change>,
    pub summary: DiffSummary,
    /// True when the other plan is already incorporated (no new content).
    pub is_noop: bool,
    pub live_tree_hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeOutcome {
    pub snapshot: Snapshot,
    pub undo_point: Snapshot,
    pub branch: Branch,
    pub summary: DiffSummary,
    pub conflicts_resolved: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GcReport {
    pub removed_snapshots: usize,
    pub removed_trees: usize,
    pub removed_blobs: usize,
    /// Kept for report/UI compatibility. Safe GC follows undo/restore/merge links as roots and
    /// never clears them, so this is always zero.
    pub cleared_undo_links: usize,
    pub freed_bytes: u64,
}

/// Read-only prediction of what "clean up old history" would remove. Shown before confirming.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GcPreview {
    pub obsolete_snapshots: usize,
    pub obsolete_trees: usize,
    pub obsolete_blobs: usize,
    pub cleared_undo_links: usize,
    pub reclaimable_bytes: u64,
}

/// One original file/directory that an interrupted or failed transaction moved aside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryFile {
    pub path: String,
    /// `backed_up`, `restored`, `ambiguous`, or `not_started`.
    pub state: String,
    pub backup_available: bool,
    pub current_present: bool,
}

/// Read-only description of a pending transaction that needs an explicit user decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryView {
    pub transaction_id: String,
    pub kind: String,
    pub phase: String,
    pub baseline_snapshot: u64,
    pub backup_dir: String,
    /// Differences between the automatic restore point and the current folder (includes any
    /// post-crash edits/new files and partially applied transaction output).
    pub changes: Vec<Change>,
    pub retained: Vec<RecoveryFile>,
    pub ambiguous: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryExport {
    pub destination: String,
    pub manifest: String,
    pub current_files: usize,
    pub original_files: usize,
    pub bytes: u64,
}

/// Actual on-disk history footprint, measured from the store's files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StorageStats {
    /// Bytes actually used by the history database, content objects and scratch data.
    pub total_disk_bytes: u64,
    /// Bytes in deduplicated content objects.
    pub content_bytes: u64,
    /// Bytes in graph/tree metadata plus database overhead.
    pub metadata_bytes: u64,
    /// Sum of all file bytes across the active plan's chain and all other saved branches.
    pub logical_bytes: u64,
    /// Logical bytes avoided by content deduplication (informational, not disk usage).
    pub saved_bytes: u64,
    pub snapshot_count: usize,
    pub blob_count: usize,
}

#[derive(Debug, Error)]
pub enum HistoryError {
    #[error("history I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("history database error: {0}")]
    Database(String),
    #[error("history data is corrupt: {0}")]
    Corrupt(String),
    #[error("history record not found: {0}")]
    NotFound(String),
    #[error("invalid history request: {0}")]
    Invalid(String),
    #[error("there are no changes to save or restore")]
    NoChanges,
    #[error("merge stopped because {0} file(s) changed in both plans")]
    ConflictingMerge(usize),
    #[error("file changed while it was being read: {0}")]
    ChangedDuringRead(String),
    #[error("restore plan is stale: {0}")]
    StalePlan(String),
    #[error("not enough free space at {location}: need {required} bytes, have {available} bytes")]
    InsufficientSpace {
        location: String,
        required: u64,
        available: u64,
    },
    #[error("recovery required: {summary}; preserved backup: {backup}")]
    RecoveryRequired { summary: String, backup: String },
    #[error(
        "transaction failed: {primary}; rollback incomplete: {rollback}; backup kept at {backup}"
    )]
    RollbackFailed {
        primary: String,
        rollback: String,
        backup: String,
    },
    #[error("cannot safely preserve metadata: {0}")]
    UnsupportedFidelity(String),
    #[error("operation cancelled")]
    Cancelled,
}

impl From<serde_json::Error> for HistoryError {
    fn from(value: serde_json::Error) -> Self {
        Self::Corrupt(value.to_string())
    }
}

/// Internal key/value maps keyed by relative path.
pub type PathMap<T> = BTreeMap<String, T>;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod p0_tests;
