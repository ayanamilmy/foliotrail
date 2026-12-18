//! Durable DAG store, guarded restore/merge application, and reachability GC.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use redb::{Database, ReadableTable, TableDefinition};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use sha2::Sha256;

use crate::transaction::{
    apply_journal, backup_root, build_journal, materialize_file_verified,
    materialize_symlink_verified, recovery_view, rollback_journal, safe_join as txn_safe_join,
    TxnJournal, TxnKind, TxnPhase,
};
use crate::tree::{
    diff_trees, folder_preview, scan_live_tree, scan_live_tree_strict, tree_hash,
    trees_content_equal, verify_blob_file, EntryKind, Tree, TreeEntry,
};
use crate::{
    Branch, BranchId, BranchKind, Change, DiffSummary, FolderPreview, GcPreview, GcReport,
    HistoryError, MergeConflict, MergeOutcome, MergePlan, MergePolicy, RecoveryExport,
    RecoveryView, RestoreOutcome, RestorePlan, SaveAsOutcome, Snapshot, SnapshotId, SnapshotKind,
    StorageStats,
};

const META: TableDefinition<&str, &[u8]> = TableDefinition::new("history-meta-v1");
const SNAPSHOTS: TableDefinition<u64, &[u8]> = TableDefinition::new("history-snapshots-v1");
const TREES: TableDefinition<&str, &[u8]> = TableDefinition::new("history-trees-v1");
const BRANCHES: TableDefinition<u64, &[u8]> = TableDefinition::new("history-branches-v1");

#[derive(Debug, Clone, Serialize, Deserialize)]
struct LegacyPending {
    undo_point: SnapshotId,
    backup: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct RepoMeta {
    next_snapshot_id: u64,
    next_branch_id: u64,
    active_branch: Option<BranchId>,
    #[serde(default)]
    pending_restore: Option<LegacyPending>,
    #[serde(default)]
    pending_txn: Option<TxnJournal>,
}

impl Default for RepoMeta {
    fn default() -> Self {
        Self {
            next_snapshot_id: 1,
            next_branch_id: 1,
            active_branch: None,
            pending_restore: None,
            pending_txn: None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RecordOptions {
    pub title: Option<String>,
    pub kind: SnapshotKind,
    /// Fixed clock for deterministic tests; production uses the wall clock.
    pub timestamp_ms: Option<i64>,
    /// Persist even when the folder content equals its parent (e.g. manual restore points).
    pub force: bool,
}

impl Default for RecordOptions {
    fn default() -> Self {
        Self {
            title: None,
            kind: SnapshotKind::Change,
            timestamp_ms: None,
            force: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct RecordOutcome {
    pub snapshot: Snapshot,
    pub summary: DiffSummary,
    pub created: bool,
}

fn db_err(err: impl std::fmt::Display) -> HistoryError {
    HistoryError::Database(err.to_string())
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .unwrap_or_default()
}

fn zero_tree() -> Tree {
    Tree::default()
}

fn trimmed_title(raw: Option<&str>) -> String {
    raw.unwrap_or_default().trim().chars().take(120).collect()
}

fn content_equal_opt(a: Option<&TreeEntry>, b: Option<&TreeEntry>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => crate::entries_same_content(a, b),
        _ => false,
    }
}

/// Recomputes the title-independent content signature for a snapshot. Used by tests and by the
/// UI to explain what changed between any two arbitrary time points.
fn default_history_dir_for(root: &Path) -> PathBuf {
    let key = root.to_string_lossy().to_lowercase();
    let digest = crate::tree::sha256_hex(key.as_bytes());
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir);
    base.join("FolioTrail").join("history").join(&digest[..24])
}

/// A single-repository file history store. All methods are synchronous and should be driven
/// from a worker thread; the Win32 UI only receives immutable overviews.
pub struct HistoryStore {
    root: PathBuf,
    data_dir: PathBuf,
    objects_dir: PathBuf,
    db: Database,
    plans: HashMap<String, RestorePlan>,
    merge_plans: HashMap<String, MergePlan>,
    /// Objects verified during this store session. Restore/plan/export preflight still re-hashes
    /// with `verify_blob_file`; this cache only avoids re-reading the same immutable object for
    /// every unchanged live file during scans.
    verified_blobs: Mutex<HashSet<String>>,
}

impl std::fmt::Debug for HistoryStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryStore")
            .field("root", &self.root)
            .field("data_dir", &self.data_dir)
            .finish_non_exhaustive()
    }
}

impl HistoryStore {
    /// Opens (or creates) history for `root`, storing metadata/objects in `data_dir`.
    /// `data_dir` is excluded if it happens to be inside the watched folder.
    pub fn open(root: &Path, data_dir: &Path) -> Result<Self, HistoryError> {
        let root = fs::canonicalize(root)?;
        if !root.is_dir() {
            return Err(HistoryError::Invalid(format!(
                "history root is not a folder: {}",
                root.display()
            )));
        }
        fs::create_dir_all(data_dir)?;
        let data_dir = fs::canonicalize(data_dir)?;
        let objects_dir = data_dir.join("objects");
        fs::create_dir_all(&objects_dir)?;
        let db_path = data_dir.join("history.redb");
        let db = Database::create(&db_path).map_err(db_err)?;
        let mut store = Self {
            root,
            data_dir,
            objects_dir,
            db,
            plans: HashMap::new(),
            merge_plans: HashMap::new(),
            verified_blobs: Mutex::new(HashSet::new()),
        };
        store.init_tables()?;
        store.recover_on_open()?;
        Ok(store)
    }

    /// Opens the per-user history location for a folder.
    pub fn open_default(root: &Path) -> Result<Self, HistoryError> {
        let canonical = fs::canonicalize(root)?;
        let data_dir = default_history_dir_for(&canonical);
        Self::open(&canonical, &data_dir)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    fn init_tables(&self) -> Result<(), HistoryError> {
        let tx = self.db.begin_write().map_err(db_err)?;
        {
            let _meta = tx.open_table(META).map_err(db_err)?;
            let _snapshots = tx.open_table(SNAPSHOTS).map_err(db_err)?;
            let _trees = tx.open_table(TREES).map_err(db_err)?;
            let _branches = tx.open_table(BRANCHES).map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        let tx = self.db.begin_write().map_err(db_err)?;
        {
            let mut table = tx.open_table(META).map_err(db_err)?;
            let existing = table.get("repo").map_err(db_err)?;
            let has_repo = existing.is_some();
            drop(existing);
            if !has_repo {
                let meta = RepoMeta::default();
                let bytes = serde_json::to_vec(&meta)?;
                table.insert("repo", bytes.as_slice()).map_err(db_err)?;
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    fn read_meta(&self) -> Result<RepoMeta, HistoryError> {
        let tx = self.db.begin_read().map_err(db_err)?;
        let table = tx.open_table(META).map_err(db_err)?;
        let guard = table.get("repo").map_err(db_err)?;
        match guard {
            Some(bytes) => Ok(serde_json::from_slice(bytes.value())?),
            None => Ok(RepoMeta::default()),
        }
    }

    fn write_meta(&self, meta: &RepoMeta) -> Result<(), HistoryError> {
        let tx = self.db.begin_write().map_err(db_err)?;
        {
            let mut table = tx.open_table(META).map_err(db_err)?;
            let bytes = serde_json::to_vec(meta)?;
            table.insert("repo", bytes.as_slice()).map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    fn pending_summary(meta: &RepoMeta) -> Option<(String, String)> {
        if let Some(journal) = &meta.pending_txn {
            return Some((
                format!(
                    "{} transaction {} needs a decision",
                    journal.kind.label(),
                    journal.txn_id
                ),
                backup_root(&PathBuf::new(), journal)
                    .to_string_lossy()
                    .into_owned(),
            ));
        }
        meta.pending_restore.as_ref().map(|legacy| {
            (
                format!(
                    "legacy pending restore (automatic point {})",
                    legacy.undo_point.0
                ),
                legacy.backup.clone(),
            )
        })
    }

    fn ensure_no_pending(&self) -> Result<RepoMeta, HistoryError> {
        let meta = self.read_meta()?;
        if let Some((summary, backup)) = Self::pending_summary(&meta) {
            let backup = if let Some(journal) = &meta.pending_txn {
                backup_root(&self.data_dir, journal)
                    .to_string_lossy()
                    .into_owned()
            } else {
                self.data_dir
                    .join("tmp")
                    .join(backup)
                    .to_string_lossy()
                    .into_owned()
            };
            return Err(HistoryError::RecoveryRequired { summary, backup });
        }
        Ok(meta)
    }

    fn persist_pending_journal(&self, journal: &TxnJournal) -> Result<(), HistoryError> {
        let mut meta = self.read_meta()?;
        meta.pending_txn = Some(journal.clone());
        self.write_meta(&meta)
    }

    fn clear_pending_txn(&self) -> Result<(), HistoryError> {
        let mut meta = self.read_meta()?;
        meta.pending_txn = None;
        self.write_meta(&meta)
    }

    fn cleanup_transaction_dir(&self, journal: &TxnJournal) {
        let backup = backup_root(&self.data_dir, journal);
        let _ = fs::remove_dir_all(&backup);
        if let Some(txn_dir) = backup.parent() {
            let _ = fs::remove_dir(txn_dir);
        }
    }

    /// Test-only legacy journal injection: old pending records have no per-step identity proofs.
    #[cfg(test)]
    pub(crate) fn simulate_interrupted_apply(
        &mut self,
        undo_point: SnapshotId,
    ) -> Result<(), HistoryError> {
        let _ = self.require_snapshot(undo_point)?;
        let mut meta = self.read_meta()?;
        meta.pending_restore = Some(LegacyPending {
            undo_point,
            backup: "simulated-interrupted".into(),
        });
        self.write_meta(&meta)?;
        fs::create_dir_all(self.data_dir.join("tmp").join("simulated-interrupted"))?;
        Ok(())
    }

    fn snapshot_from_table(
        table: &impl ReadableTable<u64, &'static [u8]>,
        id: SnapshotId,
    ) -> Result<Option<Snapshot>, HistoryError> {
        let Some(guard) = table.get(id.0).map_err(db_err)? else {
            return Ok(None);
        };
        Ok(Some(serde_json::from_slice(guard.value())?))
    }

    pub fn snapshot(&self, id: SnapshotId) -> Result<Option<Snapshot>, HistoryError> {
        let tx = self.db.begin_read().map_err(db_err)?;
        let table = tx.open_table(SNAPSHOTS).map_err(db_err)?;
        Self::snapshot_from_table(&table, id)
    }

    fn require_snapshot(&self, id: SnapshotId) -> Result<Snapshot, HistoryError> {
        self.snapshot(id)?
            .ok_or_else(|| HistoryError::NotFound(format!("saved state {}", id.0)))
    }

    /// Marks one saved point as kept. Pins are durable metadata and make the point a GC root,
    /// so deleting the plan that introduced it no longer loses the point (and its ancestors).
    pub fn set_snapshot_pinned(
        &mut self,
        id: SnapshotId,
        pinned: bool,
    ) -> Result<Snapshot, HistoryError> {
        self.ensure_no_pending()?;
        let mut snapshot = self.require_snapshot(id)?;
        if snapshot.pinned == pinned {
            return Ok(snapshot);
        }
        snapshot.pinned = pinned;
        let tx = self.db.begin_write().map_err(db_err)?;
        {
            let mut table = tx.open_table(SNAPSHOTS).map_err(db_err)?;
            let bytes = serde_json::to_vec(&snapshot)?;
            table.insert(id.0, bytes.as_slice()).map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(snapshot)
    }

    pub fn list_snapshots(&self) -> Result<Vec<Snapshot>, HistoryError> {
        let tx = self.db.begin_read().map_err(db_err)?;
        let table = tx.open_table(SNAPSHOTS).map_err(db_err)?;
        let mut out = Vec::new();
        for item in table.iter().map_err(db_err)? {
            let (_, value) = item.map_err(db_err)?;
            out.push(serde_json::from_slice::<Snapshot>(value.value())?);
        }
        out.sort_by_key(|snapshot| snapshot.id.0);
        Ok(out)
    }

    fn tree_from_table(
        table: &impl ReadableTable<&'static str, &'static [u8]>,
        id: &str,
    ) -> Result<Option<Tree>, HistoryError> {
        let Some(guard) = table.get(id).map_err(db_err)? else {
            return Ok(None);
        };
        let bytes = guard.value();
        if crate::tree::sha256_hex(bytes) != id {
            return Err(HistoryError::Corrupt(format!(
                "saved folder tree failed its content hash: {id}"
            )));
        }
        Ok(Some(serde_json::from_slice(bytes)?))
    }

    pub fn load_tree(&self, tree_id: &str) -> Result<Tree, HistoryError> {
        let tx = self.db.begin_read().map_err(db_err)?;
        let table = tx.open_table(TREES).map_err(db_err)?;
        let mut tree = Self::tree_from_table(&table, tree_id)?
            .ok_or_else(|| HistoryError::NotFound(format!("saved folder tree {tree_id}")))?;
        // Older history manifests may contain Git metadata captured before the exclusion was
        // added. Hide those entries on every read so previews, restore/merge plans, exports and
        // scans are all consistent and Git state is never an implicit restore target.
        tree.entries.retain(|path, _| {
            !path
                .split('/')
                .any(|part| part.eq_ignore_ascii_case(".git"))
        });
        Ok(tree)
    }

    pub fn tree_of(&self, snapshot: SnapshotId) -> Result<Tree, HistoryError> {
        let snapshot = self.require_snapshot(snapshot)?;
        self.load_tree(&snapshot.tree)
    }

    fn verify_tree_objects(&self, tree: &Tree) -> Result<(), HistoryError> {
        let mut verified = HashSet::new();
        for entry in tree.entries.values() {
            let Some(blob) = &entry.blob else { continue };
            if verified.insert(blob.clone()) {
                verify_blob_file(&self.objects_dir, blob)?;
            }
        }
        Ok(())
    }

    /// Adds a tree blob to a write transaction if it is not present yet.
    fn put_tree_tx(tx: &redb::WriteTransaction, tree: &Tree) -> Result<String, HistoryError> {
        let bytes = serde_json::to_vec(tree)?;
        let id = crate::tree::sha256_hex(&bytes);
        let mut table = tx.open_table(TREES).map_err(db_err)?;
        if table.get(id.as_str()).map_err(db_err)?.is_none() {
            table
                .insert(id.as_str(), bytes.as_slice())
                .map_err(db_err)?;
        }
        Ok(id)
    }

    fn list_branches_tx(
        table: &impl ReadableTable<u64, &'static [u8]>,
    ) -> Result<Vec<Branch>, HistoryError> {
        let mut branches = Vec::new();
        for item in table.iter().map_err(db_err)? {
            let (_, value) = item.map_err(db_err)?;
            branches.push(serde_json::from_slice::<Branch>(value.value())?);
        }
        branches.sort_by_key(|branch| branch.id.0);
        Ok(branches)
    }

    pub fn list_branches(&self) -> Result<Vec<Branch>, HistoryError> {
        let tx = self.db.begin_read().map_err(db_err)?;
        let table = tx.open_table(BRANCHES).map_err(db_err)?;
        Self::list_branches_tx(&table)
    }

    pub fn active_branch(&self) -> Result<Option<Branch>, HistoryError> {
        let meta = self.read_meta()?;
        let Some(id) = meta.active_branch else {
            return Ok(None);
        };
        let tx = self.db.begin_read().map_err(db_err)?;
        let table = tx.open_table(BRANCHES).map_err(db_err)?;
        let Some(value) = table.get(id.0).map_err(db_err)? else {
            return Err(HistoryError::Corrupt(format!(
                "active branch pointer is missing: {}",
                id.0
            )));
        };
        Ok(Some(serde_json::from_slice(value.value())?))
    }

    fn branch_in_table(
        table: &impl ReadableTable<u64, &'static [u8]>,
        id: BranchId,
    ) -> Result<Option<Branch>, HistoryError> {
        let Some(value) = table.get(id.0).map_err(db_err)? else {
            return Ok(None);
        };
        Ok(Some(serde_json::from_slice(value.value())?))
    }

    pub fn current_tip(&self) -> Result<Option<SnapshotId>, HistoryError> {
        Ok(self.active_branch()?.map(|branch| branch.tip))
    }

    /// Reflects the on-disk folder into history. Returns the newest existing snapshot when there
    /// is nothing new; otherwise a lightweight incremental snapshot is appended to current plan.
    pub fn ensure_initial(&mut self) -> Result<Snapshot, HistoryError> {
        if let Some(branch) = self.active_branch()? {
            if let Some(snapshot) = self.snapshot(branch.tip)? {
                return Ok(snapshot);
            }
        }
        let outcome = self.record(RecordOptions {
            kind: SnapshotKind::Initial,
            force: true,
            ..RecordOptions::default()
        })?;
        Ok(outcome.snapshot)
    }

    /// Captures a new automatic record when the folder changed since the active plan tip.
    pub fn sync(&mut self) -> Result<Option<RecordOutcome>, HistoryError> {
        let outcome = self.record(RecordOptions::default())?;
        Ok(outcome.created.then_some(outcome))
    }

    /// Creates a starred manual restore point. It is persisted even when the folder did not
    /// change, and can be named by the user (or left empty for a localized default label).
    pub fn create_restore_point(
        &mut self,
        title: Option<&str>,
    ) -> Result<RecordOutcome, HistoryError> {
        self.record(RecordOptions {
            title: Some(trimmed_title(title)),
            kind: SnapshotKind::RestorePoint,
            force: true,
            timestamp_ms: None,
        })
    }

    /// Records a saved state at the current filesystem contents.
    pub fn record(&mut self, options: RecordOptions) -> Result<RecordOutcome, HistoryError> {
        let meta = self.ensure_no_pending()?;
        let created_ms = options.timestamp_ms.unwrap_or_else(now_ms);

        let Some(active_id) = meta.active_branch else {
            let tree = scan_live_tree(
                &self.root,
                None,
                &self.objects_dir,
                Some(&self.data_dir),
                &self.verified_blobs,
            )?;
            let snapshot_id = SnapshotId(meta.next_snapshot_id);
            let branch_id = BranchId(meta.next_branch_id);
            let snapshot = Snapshot {
                id: snapshot_id,
                parents: Vec::new(),
                tree: tree_hash(&tree)?,
                created_ms,
                title: trimmed_title(options.title.as_deref()),
                pinned: false,
                kind: SnapshotKind::Initial,
                restored_from: None,
                auto_point: None,
                merged_from: None,
                stats: DiffSummary::default(),
            };
            let branch = Branch {
                id: branch_id,
                name: String::new(),
                kind: BranchKind::Main,
                tip: snapshot_id,
                created_ms,
            };
            let tx = self.db.begin_write().map_err(db_err)?;
            {
                Self::put_tree_tx(&tx, &tree)?;
                let mut snapshots = tx.open_table(SNAPSHOTS).map_err(db_err)?;
                let bytes = serde_json::to_vec(&snapshot)?;
                snapshots
                    .insert(snapshot_id.0, bytes.as_slice())
                    .map_err(db_err)?;
                let mut branches = tx.open_table(BRANCHES).map_err(db_err)?;
                let bytes = serde_json::to_vec(&branch)?;
                branches
                    .insert(branch_id.0, bytes.as_slice())
                    .map_err(db_err)?;
                let mut meta_table = tx.open_table(META).map_err(db_err)?;
                let mut next_meta = meta;
                next_meta.next_snapshot_id = next_meta.next_snapshot_id.saturating_add(1);
                next_meta.next_branch_id = next_meta.next_branch_id.saturating_add(1);
                next_meta.active_branch = Some(branch_id);
                let bytes = serde_json::to_vec(&next_meta)?;
                meta_table
                    .insert("repo", bytes.as_slice())
                    .map_err(db_err)?;
            }
            tx.commit().map_err(db_err)?;
            return Ok(RecordOutcome {
                snapshot,
                summary: DiffSummary::default(),
                created: true,
            });
        };

        let tx = self.db.begin_read().map_err(db_err)?;
        let branches_table = tx.open_table(BRANCHES).map_err(db_err)?;
        let active = Self::branch_in_table(&branches_table, active_id)?
            .ok_or_else(|| HistoryError::Corrupt("active branch was missing".into()))?;
        let snapshots_table = tx.open_table(SNAPSHOTS).map_err(db_err)?;
        let parent = Self::snapshot_from_table(&snapshots_table, active.tip)?
            .ok_or_else(|| HistoryError::Corrupt("branch tip snapshot was missing".into()))?;
        let trees_table = tx.open_table(TREES).map_err(db_err)?;
        let parent_tree = Self::tree_from_table(&trees_table, &parent.tree)?
            .ok_or_else(|| HistoryError::Corrupt("parent folder tree was missing".into()))?;
        drop(trees_table);
        drop(snapshots_table);
        drop(branches_table);
        drop(tx);

        let tree = scan_live_tree(
            &self.root,
            Some(&parent_tree),
            &self.objects_dir,
            Some(&self.data_dir),
            &self.verified_blobs,
        )?;
        let (_, stats) = diff_trees(&parent_tree, &tree);
        let must_persist =
            !stats.is_empty() || options.force || options.kind == SnapshotKind::RestorePoint;
        if !must_persist {
            return Ok(RecordOutcome {
                snapshot: parent,
                summary: stats,
                created: false,
            });
        }

        let new_id = SnapshotId(meta.next_snapshot_id);
        let mut kind = options.kind;
        if kind == SnapshotKind::Initial {
            kind = SnapshotKind::Change;
        }
        let snapshot = Snapshot {
            id: new_id,
            parents: vec![parent.id],
            tree: tree_hash(&tree)?,
            created_ms,
            title: trimmed_title(options.title.as_deref()),
            pinned: false,
            kind,
            restored_from: None,
            auto_point: None,
            merged_from: None,
            stats,
        };
        let mut updated_branch = active;
        updated_branch.tip = new_id;
        let tx = self.db.begin_write().map_err(db_err)?;
        {
            Self::put_tree_tx(&tx, &tree)?;
            let mut snapshots = tx.open_table(SNAPSHOTS).map_err(db_err)?;
            let bytes = serde_json::to_vec(&snapshot)?;
            snapshots
                .insert(new_id.0, bytes.as_slice())
                .map_err(db_err)?;
            let mut branches = tx.open_table(BRANCHES).map_err(db_err)?;
            let bytes = serde_json::to_vec(&updated_branch)?;
            branches
                .insert(updated_branch.id.0, bytes.as_slice())
                .map_err(db_err)?;
            let mut meta_table = tx.open_table(META).map_err(db_err)?;
            let mut next_meta = meta;
            next_meta.next_snapshot_id = next_meta.next_snapshot_id.saturating_add(1);
            let bytes = serde_json::to_vec(&next_meta)?;
            meta_table
                .insert("repo", bytes.as_slice())
                .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(RecordOutcome {
            snapshot,
            summary: stats,
            created: true,
        })
    }

    /// Creates a named or automatically named plan pointing at an existing saved state.
    /// This never changes files; switching effective state still requires a confirmed restore.
    pub fn create_branch(
        &mut self,
        from: SnapshotId,
        name: Option<&str>,
        timestamp_ms: Option<i64>,
    ) -> Result<Branch, HistoryError> {
        let _ = self.require_snapshot(from)?;
        let meta = self.ensure_no_pending()?;
        let created_ms = timestamp_ms.unwrap_or_else(now_ms);
        let base_name = trimmed_title(name);
        let kind = if base_name.is_empty() {
            BranchKind::Alternative
        } else {
            BranchKind::Manual
        };
        let branch_id = BranchId(meta.next_branch_id);
        let existing = self.list_branches()?;
        let mut chosen_name = base_name;
        if !chosen_name.is_empty() {
            let mut suffix = 2u32;
            while existing.iter().any(|branch| branch.name == chosen_name) {
                chosen_name = format!("{} ({suffix})", trimmed_title(name));
                suffix = suffix.saturating_add(1);
            }
        }
        let branch = Branch {
            id: branch_id,
            name: chosen_name,
            kind,
            tip: from,
            created_ms,
        };
        let tx = self.db.begin_write().map_err(db_err)?;
        {
            let mut branches = tx.open_table(BRANCHES).map_err(db_err)?;
            let bytes = serde_json::to_vec(&branch)?;
            branches
                .insert(branch_id.0, bytes.as_slice())
                .map_err(db_err)?;
            let mut meta_table = tx.open_table(META).map_err(db_err)?;
            let mut next_meta = meta;
            next_meta.next_branch_id = next_meta.next_branch_id.saturating_add(1);
            let bytes = serde_json::to_vec(&next_meta)?;
            meta_table
                .insert("repo", bytes.as_slice())
                .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(branch)
    }

    /// Deletes an alternative/manual plan pointer. Snapshots and objects remain until GC.
    pub fn delete_branch(&mut self, id: BranchId) -> Result<(), HistoryError> {
        let meta = self.ensure_no_pending()?;
        if meta.active_branch == Some(id) {
            return Err(HistoryError::Invalid(
                "the current plan cannot be deleted".into(),
            ));
        }
        let branches = self.list_branches()?;
        if branches.len() <= 1 {
            return Err(HistoryError::Invalid(
                "the last plan cannot be deleted".into(),
            ));
        }
        let tx = self.db.begin_write().map_err(db_err)?;
        {
            let mut table = tx.open_table(BRANCHES).map_err(db_err)?;
            let existed = table.remove(id.0).map_err(db_err)?.is_some();
            if !existed {
                return Err(HistoryError::NotFound(format!("plan {}", id.0)));
            }
        }
        tx.commit().map_err(db_err)?;
        Ok(())
    }

    /// Lists one folder from a historical snapshot. Strictly read-only with respect to the
    /// watched folder (it only reads the immutable manifest).
    pub fn folder(
        &self,
        snapshot: SnapshotId,
        folder: &str,
    ) -> Result<FolderPreview, HistoryError> {
        let snapshot = self.require_snapshot(snapshot)?;
        let tree = self.load_tree(&snapshot.tree)?;
        folder_preview(snapshot.id, &tree, folder)
    }

    /// Read-only diff between any two saved points.
    pub fn diff(
        &self,
        from: SnapshotId,
        to: SnapshotId,
    ) -> Result<(Vec<Change>, DiffSummary), HistoryError> {
        let old = self.tree_of(from)?;
        let new = self.tree_of(to)?;
        Ok(diff_trees(&old, &new))
    }

    /// Scans the current folder with strict content verification and builds a single-use impact
    /// preview. No watched files are modified here. The preview is bound to the target manifest,
    /// active branch tip and the exact live disk fingerprint.
    pub fn plan_restore(&mut self, target: SnapshotId) -> Result<RestorePlan, HistoryError> {
        self.plan_restore_internal(target, crate::RestoreScope::WholeFolder)
    }

    /// Builds the same strict, single-use preview for "recover only these files". The projected
    /// result keeps every unselected live file byte-for-byte; folder/ancestor conflicts are
    /// rejected rather than silently deleting a directory.
    pub fn plan_restore_selected(
        &mut self,
        target: SnapshotId,
        paths: &[String],
    ) -> Result<RestorePlan, HistoryError> {
        let normalized = normalize_selection(paths)?;
        self.plan_restore_internal(target, crate::RestoreScope::Selected(normalized))
    }

    fn plan_restore_internal(
        &mut self,
        target: SnapshotId,
        scope: crate::RestoreScope,
    ) -> Result<RestorePlan, HistoryError> {
        let meta = self.ensure_no_pending()?;
        let active_id = meta.active_branch.ok_or(HistoryError::NoChanges)?;
        let active = self
            .list_branches()?
            .into_iter()
            .find(|branch| branch.id == active_id)
            .ok_or_else(|| HistoryError::Corrupt("active branch pointer missing".into()))?;
        let current = self.require_snapshot(active.tip)?;
        let target_snapshot = self.require_snapshot(target)?;
        let target_tree = self.load_tree(&target_snapshot.tree)?;
        let live_outcome = scan_live_tree_strict(
            &self.root,
            None,
            &self.objects_dir,
            Some(&self.data_dir),
            &self.verified_blobs,
        )?;
        let live = live_outcome.tree;
        let planned_tree = match &scope {
            crate::RestoreScope::WholeFolder => target_tree.clone(),
            crate::RestoreScope::Selected(paths) => {
                project_selected_tree(&live, &target_tree, paths)?
            }
        };
        self.verify_tree_objects(&planned_tree)?;
        let unknown_paths = match &scope {
            crate::RestoreScope::WholeFolder => {
                collect_unknown_issues(live_outcome.skipped, &live, &target_tree)
            }
            crate::RestoreScope::Selected(_) => collect_selected_unknown_issues(
                live_outcome.skipped,
                &live,
                &target_tree,
                &planned_tree,
            ),
        };
        let available_bytes = available_space(&self.root);
        let (changes, summary) = diff_trees(&live, &planned_tree);
        let unchanged = live
            .entries
            .iter()
            .filter(|(path, entry)| {
                planned_tree
                    .entries
                    .get(*path)
                    .is_some_and(|other| crate::entries_same_content(entry, other))
            })
            .count();
        let required_bytes = planned_tree
            .entries
            .iter()
            .filter(|(path, new)| {
                new.kind != EntryKind::Directory
                    && !live.entries.get(*path).is_some_and(|old| {
                        old.kind == new.kind && crate::entries_same_content(old, new)
                    })
            })
            .map(|(_, entry)| entry.size)
            .sum();
        let plan_token = uuid::Uuid::new_v4().to_string();
        let backup_dir = self
            .data_dir
            .join("recovery")
            .join(&plan_token)
            .join("backup")
            .to_string_lossy()
            .into_owned();
        let planned_tree_hash = tree_hash(&planned_tree)?;
        let plan = RestorePlan {
            plan_token: plan_token.clone(),
            target,
            target_tree: target_snapshot.tree.clone(),
            planned_tree_hash,
            target_kind: target_snapshot.kind,
            target_created_ms: target_snapshot.created_ms,
            current_tip: current.id,
            current_branch: active.id,
            changes,
            summary,
            unchanged,
            target_file_count: planned_tree.file_count(),
            target_bytes: planned_tree.total_bytes(),
            live_tree_hash: tree_hash(&live)?,
            scope,
            created_ms: now_ms(),
            required_bytes,
            available_bytes,
            backup_dir,
            unknown_paths,
        };
        self.plans.insert(plan_token, plan.clone());
        Ok(plan)
    }

    /// Writes a saved state into a brand-new (or empty) folder without touching the live folder
    /// or its history. This is the safe alternative when replace cannot preserve metadata, may
    /// not fit, or the user simply prefers to keep the current copy.
    pub fn save_snapshot_as(
        &mut self,
        target: SnapshotId,
        destination: &Path,
    ) -> Result<SaveAsOutcome, HistoryError> {
        let snapshot = self.require_snapshot(target)?;
        let tree = self.load_tree(&snapshot.tree)?;
        self.verify_tree_objects(&tree)?;
        let requested = if destination.exists() {
            fs::canonicalize(destination)?
        } else {
            let parent = destination
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty());
            let parent = match parent {
                Some(parent) => fs::canonicalize(parent)?,
                None => std::env::current_dir()?,
            };
            let name = destination
                .file_name()
                .ok_or_else(|| HistoryError::Invalid("save-as destination has no name".into()))?;
            parent.join(name)
        };
        if requested.starts_with(&self.root) || requested.starts_with(&self.data_dir) {
            return Err(HistoryError::Invalid(
                "save-as destination must be outside the watched folder and its history store"
                    .into(),
            ));
        }
        if requested.exists() {
            if !requested.is_dir() {
                return Err(HistoryError::Invalid(
                    "save-as destination must be a folder".into(),
                ));
            }
            if fs::read_dir(&requested)?.next().is_some() {
                return Err(HistoryError::Invalid(
                    "save-as destination must be new or empty".into(),
                ));
            }
        } else {
            fs::create_dir_all(&requested)?;
        }
        let dest = fs::canonicalize(&requested)?;
        let mut directories: Vec<&String> = tree
            .entries
            .iter()
            .filter(|(_, entry)| entry.kind == EntryKind::Directory)
            .map(|(path, _)| path)
            .collect();
        directories.sort_by_key(|path| path.matches('/').count());
        for path in directories {
            fs::create_dir_all(txn_safe_join(&dest, path)?)?;
        }
        let mut files = 0usize;
        let mut bytes = 0u64;
        for (path, entry) in &tree.entries {
            if entry.kind == EntryKind::Directory {
                continue;
            }
            let blob = entry.blob.as_deref().ok_or_else(|| {
                HistoryError::Corrupt(format!("save-as entry has no content address: {path}"))
            })?;
            let dst = txn_safe_join(&dest, path)?;
            let source = verify_blob_file(&self.objects_dir, blob)?;
            match entry.kind {
                EntryKind::File => {
                    materialize_file_verified(&source, blob, &dst, entry.modified_ms)?;
                }
                EntryKind::Symlink => {
                    materialize_symlink_verified(&self.objects_dir, blob, &dst)?;
                }
                EntryKind::Directory => {}
            }
            files = files.saturating_add(1);
            bytes = bytes.saturating_add(entry.size);
        }
        Ok(SaveAsOutcome {
            target,
            destination: dest.to_string_lossy().into_owned(),
            files,
            bytes,
            tree_hash: snapshot.tree,
        })
    }

    /// Applies a restore after planning immediately. Kept for non-UI callers and tests; the UI
    /// must use the token-bound [`Self::execute_restore_plan`].
    pub fn restore_snapshot(&mut self, target: SnapshotId) -> Result<RestoreOutcome, HistoryError> {
        self.restore_snapshot_at(target, None)
    }

    pub fn restore_snapshot_at(
        &mut self,
        target: SnapshotId,
        timestamp_ms: Option<i64>,
    ) -> Result<RestoreOutcome, HistoryError> {
        let plan = self.plan_restore(target)?;
        self.plans.remove(&plan.plan_token);
        if plan.is_noop() {
            return Err(HistoryError::NoChanges);
        }
        self.execute_restore_plan_object(&plan, timestamp_ms)
    }

    /// Executes a restore only if its single-use token still exists. A stale preview is rejected
    /// and the caller must refresh its impact display before confirming again.
    pub fn execute_restore_plan(
        &mut self,
        plan_token: &str,
    ) -> Result<RestoreOutcome, HistoryError> {
        let Some(plan) = self.plans.remove(plan_token) else {
            return Err(HistoryError::StalePlan(
                "preview expired, was already used, or FolioTrail restarted; preview again".into(),
            ));
        };
        if plan.is_noop() {
            return Err(HistoryError::NoChanges);
        }
        self.execute_restore_plan_object(&plan, None)
    }

    fn execute_restore_plan_object(
        &mut self,
        plan: &RestorePlan,
        timestamp_ms: Option<i64>,
    ) -> Result<RestoreOutcome, HistoryError> {
        let meta = self.ensure_no_pending()?;
        let active_id = meta.active_branch.ok_or(HistoryError::NoChanges)?;
        let active = self
            .list_branches()?
            .into_iter()
            .find(|branch| branch.id == active_id)
            .ok_or_else(|| HistoryError::Corrupt("active branch pointer missing".into()))?;
        if active.id != plan.current_branch || active.tip != plan.current_tip {
            return Err(HistoryError::StalePlan(
                "current plan changed after the preview; preview the impact again".into(),
            ));
        }
        let current = self.require_snapshot(active.tip)?;
        let current_tree = self.load_tree(&current.tree)?;
        let target_snapshot = self.require_snapshot(plan.target)?;
        if target_snapshot.tree != plan.target_tree {
            return Err(HistoryError::StalePlan(
                "saved target changed after the preview; preview again".into(),
            ));
        }
        let target_tree = self.load_tree(&plan.target_tree)?;
        let live_outcome = scan_live_tree_strict(
            &self.root,
            None,
            &self.objects_dir,
            Some(&self.data_dir),
            &self.verified_blobs,
        )?;
        let live_hash = tree_hash(&live_outcome.tree)?;
        if live_hash != plan.live_tree_hash {
            return Err(HistoryError::StalePlan(
                "folder contents, identity or metadata changed after the preview; preview the impact again".into(),
            ));
        }
        let planned_tree = match &plan.scope {
            crate::RestoreScope::WholeFolder => target_tree.clone(),
            crate::RestoreScope::Selected(paths) => {
                project_selected_tree(&live_outcome.tree, &target_tree, paths)?
            }
        };
        if tree_hash(&planned_tree)? != plan.planned_tree_hash {
            return Err(HistoryError::StalePlan(
                "selected restore result changed after the preview; preview again".into(),
            ));
        }
        let live_unknown = match &plan.scope {
            crate::RestoreScope::WholeFolder => collect_unknown_issues(
                live_outcome.skipped.clone(),
                &live_outcome.tree,
                &target_tree,
            ),
            crate::RestoreScope::Selected(_) => collect_selected_unknown_issues(
                live_outcome.skipped.clone(),
                &live_outcome.tree,
                &target_tree,
                &planned_tree,
            ),
        };
        if live_unknown != plan.unknown_paths {
            return Err(HistoryError::StalePlan(
                "unknown/link entries changed after the preview; preview again".into(),
            ));
        }
        if !plan.unknown_paths.is_empty() {
            return Err(HistoryError::UnsupportedFidelity(format!(
                "{} link/placeholder entries cannot be safely preserved by replace; save the target to another folder instead",
                plan.unknown_paths.len()
            )));
        }
        let available_root = available_space(&self.root);
        let available_backup = available_space(&self.data_dir);
        for (location, available) in [
            ("watched folder", available_root),
            ("history backup store", available_backup),
        ] {
            let Some(available) = available else {
                return Err(HistoryError::UnsupportedFidelity(format!(
                    "free space for {location} could not be determined; save the target to another folder instead"
                )));
            };
            if available < plan.required_bytes {
                return Err(HistoryError::InsufficientSpace {
                    location: location.into(),
                    required: plan.required_bytes,
                    available,
                });
            }
        }
        self.verify_tree_objects(&planned_tree)?;
        let live = live_outcome.tree;
        let (_, restore_stats) = diff_trees(&live, &planned_tree);
        if restore_stats.is_empty() {
            return Err(HistoryError::NoChanges);
        }
        let (_, pre_changes) = diff_trees(&current_tree, &live);
        let undo_point = self.append_snapshot_on_active(
            &meta,
            &active,
            &live,
            SnapshotKind::AutoRestorePoint,
            "",
            timestamp_ms,
            None,
            pre_changes,
        )?;
        let created_ms = timestamp_ms.unwrap_or_else(now_ms);
        let mut journal = build_journal(
            &plan.plan_token,
            TxnKind::Restore,
            undo_point.id,
            &live,
            &planned_tree,
            created_ms,
        )?;
        if journal.live_before_tree != plan.live_tree_hash
            || journal.target_tree_hash != plan.planned_tree_hash
        {
            return Err(HistoryError::StalePlan(
                "transaction intent does not match the confirmed preview".into(),
            ));
        }
        let mut pending_meta = self.read_meta()?;
        pending_meta.pending_txn = Some(journal.clone());
        self.write_meta(&pending_meta)?;
        let apply_result = {
            let mut persist = |next: &TxnJournal| self.persist_pending_journal(next);
            apply_journal(
                &mut journal,
                &self.root,
                &self.data_dir,
                &self.objects_dir,
                &mut persist,
            )
        };
        if let Err(err) = apply_result {
            return Err(self.handle_transaction_failure(journal, err));
        }
        let verified_outcome = match scan_live_tree_strict(
            &self.root,
            None,
            &self.objects_dir,
            Some(&self.data_dir),
            &self.verified_blobs,
        ) {
            Ok(outcome) => outcome,
            Err(err) => return Err(self.handle_transaction_failure(journal, err)),
        };
        let unknown_after = match &plan.scope {
            crate::RestoreScope::WholeFolder => {
                !verified_outcome.skipped.is_empty()
                    || !fidelity_issues(&verified_outcome.tree).is_empty()
            }
            crate::RestoreScope::Selected(_) => !collect_selected_unknown_issues(
                verified_outcome.skipped.clone(),
                &live,
                &verified_outcome.tree,
                &planned_tree,
            )
            .is_empty(),
        };
        if unknown_after {
            let err = HistoryError::UnsupportedFidelity(
                "unknown link, placeholder or unsupported metadata appeared during restore verification"
                    .into(),
            );
            return Err(self.handle_transaction_failure(journal, err));
        }
        let verified = verified_outcome.tree;
        if !restored_tree_exact(&verified, &planned_tree) {
            let err = HistoryError::Corrupt(
                "read-back verification did not match the confirmed target; rolling back".into(),
            );
            return Err(self.handle_transaction_failure(journal, err));
        }
        let outcome = match self.commit_restore(
            &undo_point,
            &target_snapshot,
            plan.target,
            &live,
            &verified,
            &restore_stats,
            matches!(&plan.scope, crate::RestoreScope::Selected(_)),
            timestamp_ms,
        ) {
            Ok(outcome) => outcome,
            Err(err) => return Err(self.handle_transaction_failure(journal, err)),
        };
        self.cleanup_transaction_dir(&journal);
        Ok(outcome)
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_restore(
        &mut self,
        undo_point: &Snapshot,
        _target_snapshot: &Snapshot,
        target: SnapshotId,
        live: &Tree,
        verified: &Tree,
        _restore_stats: &DiffSummary,
        selected: bool,
        timestamp_ms: Option<i64>,
    ) -> Result<RestoreOutcome, HistoryError> {
        let created_ms = timestamp_ms.unwrap_or_else(now_ms);
        let mut pending_meta = self.read_meta()?;
        let active_id = pending_meta
            .active_branch
            .ok_or_else(|| HistoryError::Corrupt("active branch vanished during restore".into()))?;
        let mut branches = self.list_branches()?;
        let target_tree_hash = tree_hash(verified)?;
        let (mut dest_branch, _new_branch_id) = if selected {
            let branch = branches
                .iter()
                .find(|branch| branch.id == active_id)
                .cloned()
                .ok_or_else(|| {
                    HistoryError::Corrupt("active plan vanished during restore".into())
                })?;
            (branch, None)
        } else {
            let dest_index = branches
                .iter()
                .position(|branch| branch.tip == target)
                .or_else(|| branches.iter().position(|branch| branch.id == active_id));
            match dest_index {
                Some(index) if branches[index].tip == target => (branches[index].clone(), None),
                _ => {
                    let id = BranchId(pending_meta.next_branch_id);
                    pending_meta.next_branch_id = pending_meta.next_branch_id.saturating_add(1);
                    let branch = Branch {
                        id,
                        name: String::new(),
                        kind: BranchKind::Alternative,
                        tip: target,
                        created_ms,
                    };
                    branches.push(branch.clone());
                    (branch, Some(id))
                }
            }
        };
        let restore_id = SnapshotId(pending_meta.next_snapshot_id);
        pending_meta.next_snapshot_id = pending_meta.next_snapshot_id.saturating_add(1);
        let restore_stats = diff_trees(live, verified).1;
        let restore_snapshot = Snapshot {
            id: restore_id,
            parents: if selected {
                vec![undo_point.id]
            } else {
                vec![target]
            },
            tree: target_tree_hash,
            created_ms,
            title: String::new(),
            pinned: false,
            kind: SnapshotKind::Restore,
            restored_from: Some(target),
            auto_point: Some(undo_point.id),
            merged_from: None,
            stats: restore_stats,
        };
        dest_branch.tip = restore_id;
        pending_meta.pending_txn = None;
        pending_meta.active_branch = Some(dest_branch.id);
        let tx = self.db.begin_write().map_err(db_err)?;
        {
            Self::put_tree_tx(&tx, verified)?;
            let mut snapshots = tx.open_table(SNAPSHOTS).map_err(db_err)?;
            let bytes = serde_json::to_vec(&restore_snapshot)?;
            snapshots
                .insert(restore_id.0, bytes.as_slice())
                .map_err(db_err)?;
            let mut branches_table = tx.open_table(BRANCHES).map_err(db_err)?;
            let bytes = serde_json::to_vec(&dest_branch)?;
            branches_table
                .insert(dest_branch.id.0, bytes.as_slice())
                .map_err(db_err)?;
            let mut meta_table = tx.open_table(META).map_err(db_err)?;
            let bytes = serde_json::to_vec(&pending_meta)?;
            meta_table
                .insert("repo", bytes.as_slice())
                .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(RestoreOutcome {
            snapshot: restore_snapshot,
            undo_point: undo_point.clone(),
            branch: dest_branch,
            restored_from: target,
            changes: restore_stats,
        })
    }

    // Internal persistence primitive shared by restore, merge and manual points: every parameter
    // is a distinct durable field, so splitting it into a builder would add no clarity.
    #[allow(clippy::too_many_arguments)]
    fn append_snapshot_on_active(
        &mut self,
        meta: &RepoMeta,
        active: &Branch,
        tree: &Tree,
        kind: SnapshotKind,
        title: &str,
        timestamp_ms: Option<i64>,
        extra: Option<(&[SnapshotId], Option<SnapshotId>, Option<SnapshotId>)>,
        stats: DiffSummary,
    ) -> Result<Snapshot, HistoryError> {
        let mut new_meta = meta.clone();
        let new_id = SnapshotId(new_meta.next_snapshot_id);
        new_meta.next_snapshot_id = new_meta.next_snapshot_id.saturating_add(1);
        let created_ms = timestamp_ms.unwrap_or_else(now_ms);
        let (parents, restored_from, merged_from) = match extra {
            Some((parents, restored, merged)) => (parents.to_vec(), restored, merged),
            None => (vec![active.tip], None, None),
        };
        let snapshot = Snapshot {
            id: new_id,
            parents,
            tree: tree_hash(tree)?,
            created_ms,
            title: trimmed_title(Some(title)),
            pinned: false,
            kind,
            restored_from,
            auto_point: None,
            merged_from,
            stats,
        };
        let mut updated_branch = active.clone();
        updated_branch.tip = new_id;
        let tx = self.db.begin_write().map_err(db_err)?;
        {
            Self::put_tree_tx(&tx, tree)?;
            let mut snapshots = tx.open_table(SNAPSHOTS).map_err(db_err)?;
            let bytes = serde_json::to_vec(&snapshot)?;
            snapshots
                .insert(new_id.0, bytes.as_slice())
                .map_err(db_err)?;
            let mut branches = tx.open_table(BRANCHES).map_err(db_err)?;
            let bytes = serde_json::to_vec(&updated_branch)?;
            branches
                .insert(active.id.0, bytes.as_slice())
                .map_err(db_err)?;
            let mut meta_table = tx.open_table(META).map_err(db_err)?;
            let bytes = serde_json::to_vec(&new_meta)?;
            meta_table
                .insert("repo", bytes.as_slice())
                .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(snapshot)
    }

    fn handle_transaction_failure(
        &mut self,
        mut journal: TxnJournal,
        primary: HistoryError,
    ) -> HistoryError {
        journal.last_primary_error = Some(primary.to_string());
        let _ = self.persist_pending_journal(&journal);
        let report = {
            let mut persist = |next: &TxnJournal| self.persist_pending_journal(next);
            rollback_journal(&mut journal, &self.root, &self.data_dir, &mut persist)
        };
        if report.complete {
            if let Err(clear_err) = self.clear_pending_txn() {
                journal.phase = TxnPhase::RecoveryRequired;
                journal.recovery_errors = vec![format!(
                    "files were rolled back but the pending marker could not be cleared: {clear_err}"
                )];
                let _ = self.persist_pending_journal(&journal);
                return HistoryError::RollbackFailed {
                    primary: primary.to_string(),
                    rollback: format!("pending marker could not be cleared: {clear_err}"),
                    backup: backup_root(&self.data_dir, &journal)
                        .to_string_lossy()
                        .into_owned(),
                };
            }
            self.cleanup_transaction_dir(&journal);
            return primary;
        }
        journal.phase = TxnPhase::RecoveryRequired;
        journal.recovery_errors = report.errors.clone();
        journal.recovery_ambiguous = report.ambiguous.clone();
        let _ = self.persist_pending_journal(&journal);
        let rollback_detail = report
            .errors
            .iter()
            .chain(report.ambiguous.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        HistoryError::RollbackFailed {
            primary: primary.to_string(),
            rollback: if rollback_detail.is_empty() {
                "rollback incomplete".into()
            } else {
                rollback_detail
            },
            backup: backup_root(&self.data_dir, &journal)
                .to_string_lossy()
                .into_owned(),
        }
    }

    fn recover_on_open(&mut self) -> Result<(), HistoryError> {
        let meta = self.read_meta()?;
        if meta.pending_restore.is_some() {
            tracing::warn!(
                root = %self.root.display(),
                "Legacy pending restore has no step journal; leaving all files untouched for explicit recovery"
            );
            return Ok(());
        }
        let Some(mut journal) = meta.pending_txn.clone() else {
            return Ok(());
        };
        if journal.phase == TxnPhase::RecoveryRequired {
            return Ok(());
        }
        let report = {
            let mut persist = |next: &TxnJournal| self.persist_pending_journal(next);
            rollback_journal(&mut journal, &self.root, &self.data_dir, &mut persist)
        };
        if report.complete {
            if let Err(err) = self.clear_pending_txn() {
                journal.phase = TxnPhase::RecoveryRequired;
                journal.recovery_errors = vec![format!(
                    "files were safely rolled back but the pending marker could not be cleared: {err}"
                )];
                let _ = self.persist_pending_journal(&journal);
                tracing::warn!(error = %err, "Could not clear recovered transaction marker");
            } else {
                self.cleanup_transaction_dir(&journal);
                tracing::warn!(
                    root = %self.root.display(),
                    transaction = %journal.txn_id,
                    "Safely rolled back owned steps of an interrupted transaction"
                );
            }
        } else {
            journal.phase = TxnPhase::RecoveryRequired;
            journal.recovery_errors = report.errors;
            journal.recovery_ambiguous = report.ambiguous;
            let _ = self.persist_pending_journal(&journal);
            tracing::warn!(
                root = %self.root.display(),
                transaction = %journal.txn_id,
                "Interrupted transaction preserved; explicit recovery decision required"
            );
        }
        Ok(())
    }

    fn live_changes_from_baseline(
        &self,
        baseline_snapshot: SnapshotId,
    ) -> Result<(Vec<Change>, Option<TxnJournal>), HistoryError> {
        let meta = self.read_meta()?;
        let baseline_tree = self.tree_of(baseline_snapshot)?;
        let live = scan_live_tree_strict(
            &self.root,
            None,
            &self.objects_dir,
            Some(&self.data_dir),
            &self.verified_blobs,
        )?
        .tree;
        let changes = diff_trees(&baseline_tree, &live).0;
        Ok((changes, meta.pending_txn))
    }

    /// Returns a view of the pending recovery without modifying any file or journal state.
    pub fn pending_recovery(&self) -> Result<Option<RecoveryView>, HistoryError> {
        let meta = self.read_meta()?;
        if let Some(journal) = &meta.pending_txn {
            let (changes, _) = self.live_changes_from_baseline(journal.baseline_snapshot)?;
            return Ok(Some(recovery_view(
                journal,
                &self.root,
                &self.data_dir,
                changes,
            )));
        }
        if let Some(legacy) = &meta.pending_restore {
            let (changes, _) = self.live_changes_from_baseline(legacy.undo_point)?;
            return Ok(Some(RecoveryView {
                transaction_id: "legacy".into(),
                kind: "legacy".into(),
                phase: "recovery_required".into(),
                baseline_snapshot: legacy.undo_point.0,
                backup_dir: self
                    .data_dir
                    .join("tmp")
                    .join(&legacy.backup)
                    .to_string_lossy()
                    .into_owned(),
                changes,
                retained: Vec::new(),
                ambiguous: vec![
                    "legacy pending restore has no per-step identity journal; nothing was changed automatically".into(),
                ],
                errors: Vec::new(),
            }));
        }
        Ok(None)
    }

    /// Retries only provably-owned rollback steps. Returns `None` once recovery is fully resolved,
    /// or a refreshed view with remaining ambiguous paths / errors otherwise.
    pub fn retry_recovery(&mut self) -> Result<Option<RecoveryView>, HistoryError> {
        let meta = self.read_meta()?;
        if meta.pending_restore.is_some() && meta.pending_txn.is_none() {
            return Err(HistoryError::RecoveryRequired {
                summary:
                    "legacy pending restore cannot be rolled back safely without a step journal"
                        .into(),
                backup: self
                    .data_dir
                    .join("tmp")
                    .join(
                        meta.pending_restore
                            .as_ref()
                            .map(|legacy| legacy.backup.clone())
                            .unwrap_or_default(),
                    )
                    .to_string_lossy()
                    .into_owned(),
            });
        }
        let Some(mut journal) = meta.pending_txn.clone() else {
            return Ok(None);
        };
        let report = {
            let mut persist = |next: &TxnJournal| self.persist_pending_journal(next);
            rollback_journal(&mut journal, &self.root, &self.data_dir, &mut persist)
        };
        if report.complete {
            self.clear_pending_txn()?;
            self.cleanup_transaction_dir(&journal);
        } else {
            journal.phase = TxnPhase::RecoveryRequired;
            journal.recovery_errors = report.errors;
            journal.recovery_ambiguous = report.ambiguous;
            self.persist_pending_journal(&journal)?;
        }
        self.pending_recovery()
    }

    /// Explicit user decision: accept the folder as it is now. A new saved record of the current
    /// verified content is appended atomically with clearing the pending marker. The preserved
    /// backup directory is intentionally left on disk for inspection.
    pub fn accept_recovery_current(&mut self) -> Result<Snapshot, HistoryError> {
        let meta = self.read_meta()?;
        if meta.pending_txn.is_none() && meta.pending_restore.is_none() {
            return Err(HistoryError::Invalid("no pending recovery".into()));
        }
        let active_id = meta.active_branch.ok_or(HistoryError::NoChanges)?;
        let active = self
            .list_branches()?
            .into_iter()
            .find(|branch| branch.id == active_id)
            .ok_or_else(|| HistoryError::Corrupt("active branch pointer missing".into()))?;
        let prior = self.require_snapshot(active.tip)?;
        let prior_tree = self.load_tree(&prior.tree)?;
        let live = scan_live_tree_strict(
            &self.root,
            None,
            &self.objects_dir,
            Some(&self.data_dir),
            &self.verified_blobs,
        )?
        .tree;
        let stats = diff_trees(&prior_tree, &live).1;
        let new_id = SnapshotId(meta.next_snapshot_id);
        let snapshot = Snapshot {
            id: new_id,
            parents: vec![active.tip],
            tree: tree_hash(&live)?,
            created_ms: now_ms(),
            title: String::new(),
            pinned: false,
            kind: SnapshotKind::Change,
            restored_from: None,
            auto_point: None,
            merged_from: None,
            stats,
        };
        let mut updated_branch = active;
        updated_branch.tip = new_id;
        let mut next_meta = meta;
        next_meta.next_snapshot_id = next_meta.next_snapshot_id.saturating_add(1);
        next_meta.pending_txn = None;
        next_meta.pending_restore = None;
        let tx = self.db.begin_write().map_err(db_err)?;
        {
            Self::put_tree_tx(&tx, &live)?;
            let mut snapshots = tx.open_table(SNAPSHOTS).map_err(db_err)?;
            let bytes = serde_json::to_vec(&snapshot)?;
            snapshots
                .insert(new_id.0, bytes.as_slice())
                .map_err(db_err)?;
            let mut branches = tx.open_table(BRANCHES).map_err(db_err)?;
            let bytes = serde_json::to_vec(&updated_branch)?;
            branches
                .insert(updated_branch.id.0, bytes.as_slice())
                .map_err(db_err)?;
            let mut meta_table = tx.open_table(META).map_err(db_err)?;
            let bytes = serde_json::to_vec(&next_meta)?;
            meta_table
                .insert("repo", bytes.as_slice())
                .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        Ok(snapshot)
    }

    /// Exports both the current live files and the preserved original backup plus a JSON manifest
    /// to `destination`. Never mutates the tracked folder or pending state.
    pub fn export_recovery_bundle(
        &mut self,
        destination: &Path,
    ) -> Result<RecoveryExport, HistoryError> {
        let meta = self.read_meta()?;
        let Some(journal) = meta.pending_txn.as_ref() else {
            return Err(HistoryError::Invalid(
                "recovery export requires a step-journaled pending transaction".into(),
            ));
        };
        let baseline_tree = self.tree_of(journal.baseline_snapshot)?;
        let live = scan_live_tree_strict(
            &self.root,
            None,
            &self.objects_dir,
            Some(&self.data_dir),
            &self.verified_blobs,
        )?
        .tree;
        let changes = diff_trees(&baseline_tree, &live).0;
        fs::create_dir_all(destination)?;
        let dest = fs::canonicalize(destination)?;
        if dest.starts_with(&self.root) || dest.starts_with(&self.data_dir) {
            return Err(HistoryError::Invalid(
                "recovery export destination must be outside both the watched folder and history store".into(),
            ));
        }
        let current_dir = dest.join("current");
        let original_dir = dest.join("original");
        fs::create_dir_all(&current_dir)?;
        fs::create_dir_all(&original_dir)?;
        let mut current_files = 0usize;
        let mut original_files = 0usize;
        let mut bytes = 0u64;
        for (path, entry) in &live.entries {
            if entry.kind != EntryKind::File {
                continue;
            }
            let src = self.root.join(path_to_native(path));
            let dst = current_dir.join(path_to_native(path));
            let copied = copy_verified_file(&src, &dst, entry.blob.as_deref())?;
            current_files = current_files.saturating_add(1);
            bytes = bytes.saturating_add(copied);
        }
        let backup = backup_root(&self.data_dir, journal);
        if backup.exists() {
            let mut collected = Vec::new();
            collect_export_files(&backup, &backup, &mut collected)?;
            for (rel, src) in collected {
                let dst = original_dir.join(rel);
                let copied = copy_verified_file(&src, &dst, None)?;
                original_files = original_files.saturating_add(1);
                bytes = bytes.saturating_add(copied);
            }
        }
        let view = recovery_view(journal, &self.root, &self.data_dir, changes.clone());
        let manifest_value = serde_json::json!({
            "transaction_id": journal.txn_id,
            "kind": journal.kind.label(),
            "phase": view.phase,
            "baseline_snapshot": journal.baseline_snapshot.0,
            "target_tree_hash": journal.target_tree_hash,
            "backup_dir": view.backup_dir,
            "changes": changes,
            "ambiguous": view.ambiguous,
            "errors": view.errors,
            "current_files_exported": current_files,
            "original_files_exported": original_files,
            "note": "current/ and original/ are independent byte-verified copies. Resolve the pending recovery explicitly in FolioTrail before resuming writes."
        });
        let manifest_path = dest.join("manifest.json");
        fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest_value)?)?;
        Ok(RecoveryExport {
            destination: dest.to_string_lossy().into_owned(),
            manifest: manifest_path.to_string_lossy().into_owned(),
            current_files,
            original_files,
            bytes,
        })
    }

    /// Ancestors of `id` (including itself) with their topological distance from a root.
    fn ancestors_with_depth(
        &self,
        id: SnapshotId,
    ) -> Result<HashMap<SnapshotId, u32>, HistoryError> {
        let mut all_snapshots: HashMap<SnapshotId, Snapshot> = self
            .list_snapshots()?
            .into_iter()
            .map(|snapshot| (snapshot.id, snapshot))
            .collect();
        let mut depths: HashMap<SnapshotId, u32> = HashMap::new();
        let mut visiting: HashSet<SnapshotId> = HashSet::new();
        fn visit(
            id: SnapshotId,
            snapshots: &HashMap<SnapshotId, Snapshot>,
            depths: &mut HashMap<SnapshotId, u32>,
            visiting: &mut HashSet<SnapshotId>,
        ) -> u32 {
            if let Some(depth) = depths.get(&id) {
                return *depth;
            }
            if !visiting.insert(id) {
                return 0;
            }
            let depth = snapshots.get(&id).map_or(0, |snapshot| {
                snapshot
                    .parents
                    .iter()
                    .map(|parent| visit(*parent, snapshots, depths, visiting).saturating_add(1))
                    .max()
                    .unwrap_or(0)
            });
            visiting.remove(&id);
            depths.insert(id, depth);
            depth
        }
        visit(id, &all_snapshots, &mut depths, &mut visiting);
        // Keep only ancestors (the depth walk above may have populated parents' subtrees only).
        let mut allowed = HashSet::new();
        let mut queue = VecDeque::from([id]);
        while let Some(current) = queue.pop_front() {
            if !allowed.insert(current) {
                continue;
            }
            if let Some(snapshot) = all_snapshots.get(&current) {
                for parent in &snapshot.parents {
                    queue.push_back(*parent);
                }
            }
        }
        all_snapshots.clear();
        depths.retain(|key, _| allowed.contains(key));
        Ok(depths)
    }

    /// Lowest common ancestor (the newest shared saved state) of two points in the DAG.
    pub fn merge_base(
        &self,
        a: SnapshotId,
        b: SnapshotId,
    ) -> Result<Option<SnapshotId>, HistoryError> {
        let left = self.ancestors_with_depth(a)?;
        let right = self.ancestors_with_depth(b)?;
        let mut best: Option<(SnapshotId, u32, i64)> = None;
        for id in left.keys() {
            let Some(depth) = right.get(id) else { continue };
            let created = self
                .snapshot(*id)?
                .map(|snapshot| snapshot.created_ms)
                .unwrap_or(0);
            let candidate = (*id, *depth, created);
            if best.map_or(true, |current| {
                (candidate.1, candidate.2, candidate.0 .0) > (current.1, current.2, current.0 .0)
            }) {
                best = Some(candidate);
            }
        }
        Ok(best.map(|(id, _, _)| id))
    }

    fn three_way_tree(
        ours: &Tree,
        theirs: &Tree,
        base: &Tree,
        policy: &MergePolicy,
    ) -> (Tree, Vec<MergeConflict>) {
        let mut paths: BTreeSet<&str> = BTreeSet::new();
        paths.extend(ours.entries.keys().map(String::as_str));
        paths.extend(theirs.entries.keys().map(String::as_str));
        paths.extend(base.entries.keys().map(String::as_str));
        let mut merged = Tree::default();
        let mut conflicts = Vec::new();
        for path in paths {
            let original = base.entries.get(path);
            let current = ours.entries.get(path);
            let other = theirs.entries.get(path);
            let chosen: Option<TreeEntry> = if content_equal_opt(current, other) {
                current.cloned()
            } else if content_equal_opt(original, current) {
                other.cloned()
            } else if content_equal_opt(original, other) {
                current.cloned()
            } else {
                conflicts.push(MergeConflict {
                    path: path.to_owned(),
                    base_blob: original.and_then(|entry| entry.blob.clone()),
                    current_blob: current.and_then(|entry| entry.blob.clone()),
                    other_blob: other.and_then(|entry| entry.blob.clone()),
                });
                match policy {
                    MergePolicy::PreferOther => other.cloned(),
                    MergePolicy::PreferCurrent | MergePolicy::RequireClean => current.cloned(),
                }
            };
            if let Some(entry) = chosen {
                merged.entries.insert(path.to_owned(), entry);
            }
        }
        (merged, conflicts)
    }

    /// Builds a three-way "merge two plans" preview bound to the exact live disk state and stores
    /// a single-use plan token. No files are modified.
    pub fn plan_merge(&mut self, other: SnapshotId) -> Result<MergePlan, HistoryError> {
        let meta = self.ensure_no_pending()?;
        let active_id = meta.active_branch.ok_or(HistoryError::NoChanges)?;
        let active = self
            .list_branches()?
            .into_iter()
            .find(|branch| branch.id == active_id)
            .ok_or_else(|| HistoryError::Corrupt("active branch pointer missing".into()))?;
        let ours = self.require_snapshot(active.tip)?;
        let theirs = self.require_snapshot(other)?;
        let ours_tree = self.load_tree(&ours.tree)?;
        let theirs_tree = self.load_tree(&theirs.tree)?;
        let live_outcome = scan_live_tree_strict(
            &self.root,
            None,
            &self.objects_dir,
            Some(&self.data_dir),
            &self.verified_blobs,
        )?;
        if !trees_content_equal(&live_outcome.tree, &ours_tree)
            || !live_outcome
                .tree
                .entries
                .keys()
                .eq(ours_tree.entries.keys())
        {
            return Err(HistoryError::StalePlan(
                "folder differs from the current saved plan; save or restore current files before merging".into(),
            ));
        }
        let base_id = self.merge_base(ours.id, other)?;
        let base_tree = match base_id {
            Some(id) => self.tree_of(id)?,
            None => zero_tree(),
        };
        let (preview_tree, conflicts) = Self::three_way_tree(
            &ours_tree,
            &theirs_tree,
            &base_tree,
            &MergePolicy::PreferCurrent,
        );
        let unknown = collect_unknown_issues(
            live_outcome.skipped.clone(),
            &live_outcome.tree,
            &theirs_tree,
        );
        if !unknown.is_empty() {
            return Err(HistoryError::UnsupportedFidelity(format!(
                "{} link, placeholder or unsupported-metadata entries cannot be merged safely by replace; use read-only Git/history or save as",
                unknown.len()
            )));
        }
        let (changes, summary) = diff_trees(&ours_tree, &preview_tree);
        let is_noop = conflicts.is_empty() && summary.is_empty();
        let plan_token = uuid::Uuid::new_v4().to_string();
        let plan = MergePlan {
            plan_token: plan_token.clone(),
            current_branch: active.id,
            current: ours.id,
            other,
            base: base_id,
            conflicts,
            changes,
            summary,
            is_noop,
            live_tree_hash: tree_hash(&live_outcome.tree)?,
        };
        self.merge_plans.insert(plan_token, plan.clone());
        Ok(plan)
    }

    /// Applies a merge after confirmation using the token from a fresh preview. Single-use token,
    /// strict live-state binding, automatic pre-merge point, transactional journal and final
    /// read-back verification. `RequireClean` never writes when conflicts exist.
    pub fn execute_merge_plan(
        &mut self,
        plan_token: &str,
        policy: MergePolicy,
    ) -> Result<MergeOutcome, HistoryError> {
        let Some(plan) = self.merge_plans.get(plan_token).cloned() else {
            return Err(HistoryError::StalePlan(
                "merge preview expired or was already used; preview again".into(),
            ));
        };
        if plan.is_noop {
            return Err(HistoryError::NoChanges);
        }
        if !plan.conflicts.is_empty() && matches!(policy, MergePolicy::RequireClean) {
            return Err(HistoryError::ConflictingMerge(plan.conflicts.len()));
        }
        self.merge_plans.remove(plan_token);
        self.execute_merge_plan_object(&plan, policy)
    }

    fn execute_merge_plan_object(
        &mut self,
        plan: &MergePlan,
        policy: MergePolicy,
    ) -> Result<MergeOutcome, HistoryError> {
        let meta = self.ensure_no_pending()?;
        let active_id = meta.active_branch.ok_or(HistoryError::NoChanges)?;
        let active = self
            .list_branches()?
            .into_iter()
            .find(|branch| branch.id == active_id)
            .ok_or_else(|| HistoryError::Corrupt("active branch pointer missing".into()))?;
        if active.id != plan.current_branch || active.tip != plan.current {
            return Err(HistoryError::StalePlan(
                "current saved state changed after merge preview; preview again".into(),
            ));
        }
        let ours = self.require_snapshot(active.tip)?;
        let theirs = self.require_snapshot(plan.other)?;
        let ours_tree = self.load_tree(&ours.tree)?;
        let theirs_tree = self.load_tree(&theirs.tree)?;
        let base_tree = match plan.base {
            Some(id) => self.tree_of(id)?,
            None => zero_tree(),
        };
        let live_outcome = scan_live_tree_strict(
            &self.root,
            None,
            &self.objects_dir,
            Some(&self.data_dir),
            &self.verified_blobs,
        )?;
        if tree_hash(&live_outcome.tree)? != plan.live_tree_hash
            || !trees_content_equal(&live_outcome.tree, &ours_tree)
        {
            return Err(HistoryError::StalePlan(
                "folder contents, identity or metadata changed after merge preview; preview again"
                    .into(),
            ));
        }
        let unknown = collect_unknown_issues(
            live_outcome.skipped.clone(),
            &live_outcome.tree,
            &theirs_tree,
        );
        if !unknown.is_empty() {
            return Err(HistoryError::UnsupportedFidelity(format!(
                "{} link, placeholder or unsupported-metadata entries cannot be merged safely by replace",
                unknown.len()
            )));
        }
        let live = live_outcome.tree;
        let (merged_tree, conflicts) =
            Self::three_way_tree(&ours_tree, &theirs_tree, &base_tree, &policy);
        if !conflicts.is_empty() && matches!(policy, MergePolicy::RequireClean) {
            return Err(HistoryError::ConflictingMerge(conflicts.len()));
        }
        self.verify_tree_objects(&merged_tree)?;
        let required_bytes = merged_tree
            .entries
            .iter()
            .filter(|(path, new)| {
                new.kind != EntryKind::Directory
                    && !live.entries.get(*path).is_some_and(|old| {
                        old.kind == new.kind && crate::entries_same_content(old, new)
                    })
            })
            .map(|(_, entry)| entry.size)
            .sum::<u64>();
        for (location, available) in [
            ("watched folder", available_space(&self.root)),
            ("history backup store", available_space(&self.data_dir)),
        ] {
            let Some(available) = available else {
                return Err(HistoryError::UnsupportedFidelity(format!(
                    "free space for {location} could not be determined"
                )));
            };
            if available < required_bytes {
                return Err(HistoryError::InsufficientSpace {
                    location: location.into(),
                    required: required_bytes,
                    available,
                });
            }
        }
        let resolved = conflicts.len();
        let created_ms = now_ms();
        let (_, pre_changes) = diff_trees(&ours_tree, &live);
        let undo_point = self.append_snapshot_on_active(
            &meta,
            &active,
            &live,
            SnapshotKind::AutoRestorePoint,
            "",
            None,
            None,
            pre_changes,
        )?;
        let mut journal = build_journal(
            &plan.plan_token,
            TxnKind::Merge,
            undo_point.id,
            &live,
            &merged_tree,
            created_ms,
        )?;
        let mut pending_meta = self.read_meta()?;
        pending_meta.pending_txn = Some(journal.clone());
        self.write_meta(&pending_meta)?;
        let apply_result = {
            let mut persist = |next: &TxnJournal| self.persist_pending_journal(next);
            apply_journal(
                &mut journal,
                &self.root,
                &self.data_dir,
                &self.objects_dir,
                &mut persist,
            )
        };
        if let Err(err) = apply_result {
            return Err(self.handle_transaction_failure(journal, err));
        }
        let verified = match scan_live_tree_strict(
            &self.root,
            None,
            &self.objects_dir,
            Some(&self.data_dir),
            &self.verified_blobs,
        ) {
            Ok(outcome)
                if outcome.skipped.is_empty() && fidelity_issues(&outcome.tree).is_empty() =>
            {
                outcome.tree
            }
            Ok(_) => {
                let err = HistoryError::UnsupportedFidelity(
                    "unknown link or placeholder appeared during merge verification".into(),
                );
                return Err(self.handle_transaction_failure(journal, err));
            }
            Err(err) => return Err(self.handle_transaction_failure(journal, err)),
        };
        if !restored_tree_exact(&verified, &merged_tree) {
            let err = HistoryError::Corrupt(
                "merge read-back verification did not match the planned folder; rolling back"
                    .into(),
            );
            return Err(self.handle_transaction_failure(journal, err));
        }
        let apply_stats = diff_trees(&live, &verified).1;
        let merge_id = SnapshotId(pending_meta.next_snapshot_id);
        pending_meta.next_snapshot_id = pending_meta.next_snapshot_id.saturating_add(1);
        let merge_snapshot = Snapshot {
            id: merge_id,
            parents: vec![undo_point.id, plan.other],
            tree: tree_hash(&verified)?,
            created_ms,
            title: String::new(),
            pinned: false,
            kind: SnapshotKind::Merge,
            restored_from: None,
            auto_point: Some(undo_point.id),
            merged_from: Some(plan.other),
            stats: apply_stats,
        };
        let mut merged_branch = active.clone();
        merged_branch.tip = merge_id;
        pending_meta.active_branch = Some(merged_branch.id);
        pending_meta.pending_txn = None;
        let tx_result = (|| -> Result<(), HistoryError> {
            let tx = self.db.begin_write().map_err(db_err)?;
            {
                Self::put_tree_tx(&tx, &verified)?;
                let mut snapshots = tx.open_table(SNAPSHOTS).map_err(db_err)?;
                let bytes = serde_json::to_vec(&merge_snapshot)?;
                snapshots
                    .insert(merge_id.0, bytes.as_slice())
                    .map_err(db_err)?;
                let mut branches = tx.open_table(BRANCHES).map_err(db_err)?;
                let bytes = serde_json::to_vec(&merged_branch)?;
                branches
                    .insert(merged_branch.id.0, bytes.as_slice())
                    .map_err(db_err)?;
                let mut meta_table = tx.open_table(META).map_err(db_err)?;
                let bytes = serde_json::to_vec(&pending_meta)?;
                meta_table
                    .insert("repo", bytes.as_slice())
                    .map_err(db_err)?;
            }
            tx.commit().map_err(db_err)?;
            Ok(())
        })();
        if let Err(err) = tx_result {
            return Err(self.handle_transaction_failure(journal, err));
        }
        self.cleanup_transaction_dir(&journal);
        Ok(MergeOutcome {
            snapshot: merge_snapshot,
            undo_point,
            branch: merged_branch,
            summary: apply_stats,
            conflicts_resolved: resolved,
        })
    }

    /// Backwards-compatible immediate merge API for tests/non-UI callers. Plans and executes in
    /// one call; the UI confirms a token-bound preview via [`Self::execute_merge_plan`].
    pub fn execute_merge(
        &mut self,
        other: SnapshotId,
        policy: MergePolicy,
    ) -> Result<MergeOutcome, HistoryError> {
        let plan = self.plan_merge(other)?;
        if plan.is_noop {
            return Err(HistoryError::NoChanges);
        }
        if !plan.conflicts.is_empty() && matches!(policy, MergePolicy::RequireClean) {
            return Err(HistoryError::ConflictingMerge(plan.conflicts.len()));
        }
        self.merge_plans.remove(&plan.plan_token);
        self.execute_merge_plan_object(&plan, policy)
    }

    fn object_stats(&self) -> Result<(u64, usize, u64), HistoryError> {
        let objects = self.objects_dir.clone();
        let mut count = 0usize;
        let mut bytes = 0u64;
        for prefix in fs::read_dir(&objects)? {
            let prefix = prefix?;
            if !prefix.file_type()?.is_dir() || prefix.file_name() == ".tmp" {
                continue;
            }
            for object in fs::read_dir(prefix.path())? {
                let object = object?;
                if object.file_type()?.is_file() {
                    count = count.saturating_add(1);
                    bytes = bytes.saturating_add(object.metadata()?.len());
                }
            }
        }
        Ok((bytes, count, 0))
    }

    /// Predicts the effect of garbage collection without touching a single file, so the UI can
    /// show the impact of this cleanup before the user confirms it.
    pub fn gc_preview(&self) -> Result<GcPreview, HistoryError> {
        self.gc_preview_with(false)
    }

    /// Preview cleanup. With `forget_undo_links` the user explicitly accepts that existing
    /// undo/restore/merge buttons may lose their targets so abandoned plans can be reclaimed.
    pub fn gc_preview_with(&self, forget_undo_links: bool) -> Result<GcPreview, HistoryError> {
        self.ensure_no_pending()?;
        let snapshots = self.list_snapshots()?;
        let by_id: BTreeMap<SnapshotId, Snapshot> = snapshots
            .iter()
            .cloned()
            .map(|snapshot| (snapshot.id, snapshot))
            .collect();
        let mut reachable = HashSet::new();
        let mut queue: VecDeque<SnapshotId> = self
            .list_branches()?
            .into_iter()
            .map(|branch| branch.tip)
            .collect();
        queue.extend(
            snapshots
                .iter()
                .filter(|snapshot| snapshot.pinned)
                .map(|snapshot| snapshot.id),
        );
        while let Some(id) = queue.pop_front() {
            if !reachable.insert(id) {
                continue;
            }
            if let Some(snapshot) = by_id.get(&id) {
                queue.extend(snapshot.parents.iter().copied());
                if !forget_undo_links {
                    queue.extend(snapshot.auto_point);
                    queue.extend(snapshot.restored_from);
                    queue.extend(snapshot.merged_from);
                }
            }
        }
        let cleared_undo_links = if forget_undo_links {
            snapshots
                .iter()
                .filter(|snapshot| reachable.contains(&snapshot.id))
                .map(|snapshot| {
                    [
                        snapshot.auto_point,
                        snapshot.restored_from,
                        snapshot.merged_from,
                    ]
                    .into_iter()
                    .flatten()
                    .filter(|target| !reachable.contains(target))
                    .count()
                })
                .sum()
        } else {
            0
        };
        let mut reachable_trees = HashSet::new();
        for id in &reachable {
            if let Some(snapshot) = by_id.get(id) {
                reachable_trees.insert(snapshot.tree.clone());
            }
        }
        let tx = self.db.begin_read().map_err(db_err)?;
        let tree_table = tx.open_table(TREES).map_err(db_err)?;
        let all_tree_ids: HashSet<String> = tree_table
            .iter()
            .map_err(db_err)?
            .filter_map(|item| item.ok().map(|(key, _)| key.value().to_owned()))
            .collect();
        let mut reachable_blobs = HashSet::new();
        for id in &reachable_trees {
            if let Some(tree) = Self::tree_from_table(&tree_table, id)? {
                for entry in tree.entries.values() {
                    if let Some(blob) = &entry.blob {
                        reachable_blobs.insert(blob.clone());
                    }
                }
            }
        }
        drop(tree_table);
        drop(tx);
        let mut obsolete_blobs = 0usize;
        let mut reclaimable_bytes = 0u64;
        for prefix in fs::read_dir(&self.objects_dir)? {
            let prefix = prefix?;
            if !prefix.file_type()?.is_dir() || prefix.file_name() == ".tmp" {
                continue;
            }
            let prefix_name = prefix.file_name().to_string_lossy().into_owned();
            for object in fs::read_dir(prefix.path())? {
                let object = object?;
                if !object.file_type()?.is_file() {
                    continue;
                }
                let blob = format!("{prefix_name}{}", object.file_name().to_string_lossy());
                if !reachable_blobs.contains(&blob) {
                    obsolete_blobs = obsolete_blobs.saturating_add(1);
                    reclaimable_bytes = reclaimable_bytes.saturating_add(object.metadata()?.len());
                }
            }
        }
        Ok(GcPreview {
            obsolete_snapshots: snapshots.len().saturating_sub(reachable.len()),
            obsolete_trees: all_tree_ids.len().saturating_sub(reachable_trees.len()),
            obsolete_blobs,
            cleared_undo_links,
            reclaimable_bytes,
        })
    }

    /// Measures the store's actual files on disk (the only honest denominator for "history uses
    /// X MB"), alongside the logical duplication avoided by content addressing.
    pub fn storage_stats(&self) -> Result<StorageStats, HistoryError> {
        let mut total_disk_bytes = 0u64;
        let mut stack = vec![self.data_dir.clone()];
        while let Some(dir) = stack.pop() {
            for child in fs::read_dir(&dir)? {
                let child = child?;
                let metadata = child.metadata()?;
                if metadata.is_dir() {
                    stack.push(child.path());
                } else if metadata.is_file() {
                    total_disk_bytes = total_disk_bytes.saturating_add(metadata.len());
                }
            }
        }
        let (content_bytes, blob_count, _) = self.object_stats()?;
        let snapshots = self.list_snapshots()?;
        let trees = self.list_snapshot_trees_loaded(&snapshots)?;
        let logical_bytes = trees
            .iter()
            .map(Tree::total_bytes)
            .fold(0u64, u64::saturating_add);
        let unique_live_bytes: u64 = trees
            .iter()
            .flat_map(|tree| tree.entries.values())
            .filter(|entry| entry.kind == EntryKind::File && entry.blob.is_some())
            .map(|entry| (entry.blob.clone().unwrap_or_default(), entry.size))
            .collect::<HashMap<String, u64>>()
            .values()
            .copied()
            .fold(0u64, u64::saturating_add);
        let saved_bytes = logical_bytes.saturating_sub(unique_live_bytes);
        Ok(StorageStats {
            total_disk_bytes,
            content_bytes,
            metadata_bytes: total_disk_bytes.saturating_sub(content_bytes),
            logical_bytes,
            saved_bytes,
            snapshot_count: snapshots.len(),
            blob_count,
        })
    }

    fn list_snapshot_trees_loaded(
        &self,
        snapshots: &[Snapshot],
    ) -> Result<Vec<Tree>, HistoryError> {
        let mut cache: BTreeMap<String, Tree> = BTreeMap::new();
        let mut out = Vec::with_capacity(snapshots.len());
        for snapshot in snapshots {
            if let Some(tree) = cache.get(&snapshot.tree) {
                out.push(tree.clone());
                continue;
            }
            let tree = self.load_tree(&snapshot.tree)?;
            cache.insert(snapshot.tree.clone(), tree.clone());
            out.push(tree);
        }
        Ok(out)
    }

    /// Removes snapshots, manifests and blobs that are no longer reachable from any plan, pin,
    /// parent chain, or undo/restore/merge reference. The database is compacted to return space
    /// to the OS. Unreachable undo links are never silently cleared.
    pub fn garbage_collect(&mut self) -> Result<GcReport, HistoryError> {
        self.garbage_collect_with(false)
    }

    /// Explicit cleanup mode. `forget_undo_links = false` is safe: references remain roots.
    /// Passing `true` is the user's deliberate choice to forget live undo/restore/merge links
    /// so abandoned plans and their unique blobs may be reclaimed.
    pub fn garbage_collect_with(
        &mut self,
        forget_undo_links: bool,
    ) -> Result<GcReport, HistoryError> {
        self.ensure_no_pending()?;
        let before = self.storage_stats()?.total_disk_bytes;
        let snapshots = self.list_snapshots()?;
        let raw_by_id: BTreeMap<SnapshotId, Snapshot> = snapshots
            .iter()
            .cloned()
            .map(|snapshot| (snapshot.id, snapshot))
            .collect();
        let mut reachable: HashSet<SnapshotId> = HashSet::new();
        let mut queue: VecDeque<SnapshotId> = self
            .list_branches()?
            .into_iter()
            .map(|branch| branch.tip)
            .collect();
        queue.extend(
            snapshots
                .iter()
                .filter(|snapshot| snapshot.pinned)
                .map(|snapshot| snapshot.id),
        );
        while let Some(id) = queue.pop_front() {
            if !reachable.insert(id) {
                continue;
            }
            let Some(snapshot) = raw_by_id.get(&id) else {
                continue;
            };
            queue.extend(snapshot.parents.iter().copied());
            if !forget_undo_links {
                queue.extend(snapshot.auto_point);
                queue.extend(snapshot.restored_from);
                queue.extend(snapshot.merged_from);
            }
        }
        let mut cleared_undo_links = 0usize;
        let mut cleared_snapshots = Vec::new();
        if forget_undo_links {
            for snapshot in &snapshots {
                if !reachable.contains(&snapshot.id) {
                    continue;
                }
                let mut cleaned = snapshot.clone();
                if cleaned
                    .auto_point
                    .is_some_and(|target| !reachable.contains(&target))
                {
                    cleaned.auto_point = None;
                    cleared_undo_links = cleared_undo_links.saturating_add(1);
                }
                if cleaned
                    .restored_from
                    .is_some_and(|target| !reachable.contains(&target))
                {
                    cleaned.restored_from = None;
                    cleared_undo_links = cleared_undo_links.saturating_add(1);
                }
                if cleaned
                    .merged_from
                    .is_some_and(|target| !reachable.contains(&target))
                {
                    cleaned.merged_from = None;
                    cleared_undo_links = cleared_undo_links.saturating_add(1);
                }
                if cleaned.auto_point != snapshot.auto_point
                    || cleaned.restored_from != snapshot.restored_from
                    || cleaned.merged_from != snapshot.merged_from
                {
                    cleared_snapshots.push(cleaned);
                }
            }
        }
        let by_id: BTreeMap<SnapshotId, Snapshot> = snapshots
            .iter()
            .cloned()
            .map(|snapshot| (snapshot.id, snapshot))
            .collect();

        let mut reachable_trees: HashSet<String> = HashSet::new();
        let mut reachable_blobs: HashSet<String> = HashSet::new();
        for id in &reachable {
            if let Some(snapshot) = by_id.get(id) {
                reachable_trees.insert(snapshot.tree.clone());
            }
        }
        let all_trees = {
            let tx = self.db.begin_read().map_err(db_err)?;
            let table = tx.open_table(TREES).map_err(db_err)?;
            let mut map: HashMap<String, Tree> = HashMap::new();
            for item in table.iter().map_err(db_err)? {
                let (key, value) = item.map_err(db_err)?;
                let id = key.value().to_owned();
                let bytes = value.value();
                if crate::tree::sha256_hex(bytes) != id {
                    return Err(HistoryError::Corrupt(format!(
                        "saved folder tree failed its content hash: {id}"
                    )));
                }
                map.insert(id, serde_json::from_slice(bytes)?);
            }
            map
        };
        for tree_id in &reachable_trees {
            if let Some(tree) = all_trees.get(tree_id) {
                for entry in tree.entries.values() {
                    if let Some(blob) = &entry.blob {
                        reachable_blobs.insert(blob.clone());
                    }
                }
            }
        }

        let mut removed_snapshots = 0usize;
        let tx = self.db.begin_write().map_err(db_err)?;
        {
            let mut snapshots_table = tx.open_table(SNAPSHOTS).map_err(db_err)?;
            let obsolete: Vec<u64> = snapshots
                .iter()
                .filter(|snapshot| !reachable.contains(&snapshot.id))
                .map(|snapshot| snapshot.id.0)
                .collect();
            for id in &obsolete {
                if snapshots_table.remove(*id).map_err(db_err)?.is_some() {
                    removed_snapshots = removed_snapshots.saturating_add(1);
                }
            }
            for snapshot in &cleared_snapshots {
                let bytes = serde_json::to_vec(snapshot)?;
                snapshots_table
                    .insert(snapshot.id.0, bytes.as_slice())
                    .map_err(db_err)?;
            }
            let mut trees_table = tx.open_table(TREES).map_err(db_err)?;
            for tree_id in all_trees.keys() {
                if !reachable_trees.contains(tree_id) {
                    trees_table.remove(tree_id.as_str()).map_err(db_err)?;
                }
            }
        }
        tx.commit().map_err(db_err)?;
        let removed_trees = all_trees
            .keys()
            .filter(|id| !reachable_trees.contains(*id))
            .count();

        let mut removed_blobs = 0usize;
        for prefix in fs::read_dir(&self.objects_dir)? {
            let prefix = prefix?;
            if !prefix.file_type()?.is_dir() {
                continue;
            }
            if prefix.file_name() == ".tmp" {
                let _ = fs::remove_dir_all(prefix.path());
                continue;
            }
            let prefix_name = prefix.file_name().to_string_lossy().into_owned();
            for object in fs::read_dir(prefix.path())? {
                let object = object?;
                if !object.file_type()?.is_file() {
                    continue;
                }
                let suffix = object.file_name().to_string_lossy().into_owned();
                let blob = format!("{prefix_name}{suffix}");
                if !reachable_blobs.contains(&blob) {
                    fs::remove_file(object.path())?;
                    removed_blobs = removed_blobs.saturating_add(1);
                }
            }
        }
        let _ = self.db.compact().map_err(db_err)?;
        let after = self.storage_stats()?.total_disk_bytes;
        Ok(GcReport {
            removed_snapshots,
            removed_trees,
            removed_blobs,
            cleared_undo_links,
            freed_bytes: before.saturating_sub(after),
        })
    }
}

fn restored_tree_exact(actual: &Tree, target: &Tree) -> bool {
    if actual.entries.len() != target.entries.len() {
        return false;
    }
    for (path, expected) in &target.entries {
        let Some(got) = actual.entries.get(path) else {
            return false;
        };
        if got.kind != expected.kind || !crate::entries_same_content(got, expected) {
            return false;
        }
        if expected.kind == EntryKind::File && got.modified_ms != expected.modified_ms {
            return false;
        }
    }
    true
}

fn path_to_native(rel: &str) -> PathBuf {
    rel.split('/').collect()
}

fn copy_verified_file(
    src: &Path,
    dst: &Path,
    expected_blob: Option<&str>,
) -> Result<u64, HistoryError> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = dst.with_file_name(format!(".foliotrail-export-{}.part", uuid::Uuid::new_v4()));
    let result = (|| -> Result<u64, HistoryError> {
        let mut input = fs::File::open(src)?;
        let mut output = fs::File::create(&tmp)?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 128 * 1024];
        let mut total = 0u64;
        loop {
            let read = input.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            output.write_all(&buffer[..read])?;
            total = total.saturating_add(read as u64);
        }
        output.sync_all()?;
        drop(output);
        let hash = format!("{:x}", hasher.finalize());
        if expected_blob.is_some_and(|expected| expected != hash) {
            return Err(HistoryError::Corrupt(format!(
                "source file failed SHA-256 before recovery export: {}",
                src.display()
            )));
        }
        fs::rename(&tmp, dst)?;
        let (verified, _) = crate::tree::hash_file_path(dst)?;
        if verified != hash {
            return Err(HistoryError::Corrupt(format!(
                "exported recovery copy failed read-back verification: {}",
                dst.display()
            )));
        }
        Ok(total)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn collect_export_files(
    base: &Path,
    dir: &Path,
    out: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<(), HistoryError> {
    for child in fs::read_dir(dir)? {
        let child = child?;
        let path = child.path();
        let meta = fs::symlink_metadata(&path)?;
        let rel = path
            .strip_prefix(base)
            .map_err(|_| HistoryError::Invalid("export path escaped backup root".into()))?
            .to_path_buf();
        if meta.is_dir() && !is_link_meta(&meta) {
            collect_export_files(base, &path, out)?;
        } else if meta.is_file() && !is_link_meta(&meta) {
            out.push((rel, path));
        }
    }
    Ok(())
}

fn is_link_meta(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn available_space(path: &Path) -> Option<u64> {
    #[cfg(test)]
    if let Some(bytes) = crate::faults::free_space_override() {
        return Some(bytes);
    }
    #[cfg(windows)]
    {
        os_win::query_path_free_space_sync(path)
    }
    #[cfg(unix)]
    {
        rustix::fs::statvfs(path)
            .ok()
            .map(|stat| stat.f_bavail.saturating_mul(stat.f_frsize))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = path;
        None
    }
}

fn fidelity_issues(tree: &Tree) -> Vec<crate::SkippedEntry> {
    tree.entries
        .iter()
        .filter_map(|(path, entry)| {
            entry.fidelity.as_ref().map(|reason| crate::SkippedEntry {
                path: path.clone(),
                reason: reason.clone(),
            })
        })
        .collect()
}

fn collect_unknown_issues(
    mut issues: Vec<crate::SkippedEntry>,
    live: &Tree,
    target: &Tree,
) -> Vec<crate::SkippedEntry> {
    for issue in fidelity_issues(live)
        .into_iter()
        .chain(fidelity_issues(target))
    {
        if !issues.iter().any(|known| known.path == issue.path) {
            issues.push(issue);
        }
    }
    issues.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.reason.cmp(&b.reason)));
    issues
}

fn normalize_selection(paths: &[String]) -> Result<Vec<String>, HistoryError> {
    if paths.is_empty() {
        return Err(HistoryError::Invalid(
            "select at least one saved file to recover".into(),
        ));
    }
    let mut normalized = BTreeSet::new();
    for raw in paths {
        let path = raw.trim_matches('/');
        if path.is_empty()
            || path.contains('\\')
            || path.chars().any(|ch| ch == '\0' || ch == ':')
            || path
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(HistoryError::Invalid(format!(
                "unsafe or empty selection path: {raw}"
            )));
        }
        normalized.insert(path.to_owned());
    }
    Ok(normalized.into_iter().collect())
}

fn project_selected_tree(
    live: &Tree,
    target: &Tree,
    selected: &[String],
) -> Result<Tree, HistoryError> {
    let mut projected = live.clone();
    for path in selected {
        let live_entry = live.entries.get(path);
        let target_entry = target.entries.get(path);
        if live_entry.is_some_and(|entry| entry.kind == EntryKind::Directory)
            || target_entry.is_some_and(|entry| entry.kind == EntryKind::Directory)
        {
            return Err(HistoryError::Invalid(format!(
                "cannot selectively restore folder {path}; restore the folder as a whole"
            )));
        }
        if live_entry.is_none() && target_entry.is_none() {
            return Err(HistoryError::Invalid(format!(
                "path is in neither the current folder nor the saved state: {path}"
            )));
        }
        if let Some(entry) = target_entry {
            let parts: Vec<&str> = path.split('/').collect();
            for depth in 1..parts.len() {
                let ancestor = parts[..depth].join("/");
                if let Some(existing) = projected.entries.get(&ancestor) {
                    if existing.kind != EntryKind::Directory {
                        return Err(HistoryError::Invalid(format!(
                            "cannot restore {path}: its parent {ancestor} is a file in the current folder; resolve that conflict first"
                        )));
                    }
                } else {
                    let parent = target.entries.get(&ancestor).ok_or_else(|| {
                        HistoryError::Corrupt(format!(
                            "saved target manifest is missing parent folder {ancestor} for {path}"
                        ))
                    })?;
                    if parent.kind != EntryKind::Directory {
                        return Err(HistoryError::Corrupt(format!(
                            "saved target parent {ancestor} for {path} is not a folder"
                        )));
                    }
                    projected.entries.insert(ancestor, parent.clone());
                }
            }
            projected.entries.insert(path.clone(), entry.clone());
        } else {
            projected.entries.remove(path);
        }
    }
    Ok(projected)
}

fn selected_touches_path(changed: &[Change], issue_path: &str) -> bool {
    changed.iter().any(|change| {
        change.path == issue_path
            || change
                .path
                .strip_prefix(issue_path)
                .is_some_and(|rest| rest.starts_with('/'))
            || issue_path
                .strip_prefix(&change.path)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

fn collect_selected_unknown_issues(
    skipped: Vec<crate::SkippedEntry>,
    live: &Tree,
    target: &Tree,
    planned: &Tree,
) -> Vec<crate::SkippedEntry> {
    let (changed, _) = diff_trees(live, planned);
    let mut issues: Vec<crate::SkippedEntry> = skipped
        .into_iter()
        .filter(|issue| selected_touches_path(&changed, &issue.path))
        .collect();
    for issue in fidelity_issues(live)
        .into_iter()
        .chain(fidelity_issues(target))
    {
        if selected_touches_path(&changed, &issue.path)
            && !issues.iter().any(|known| known.path == issue.path)
        {
            issues.push(issue);
        }
    }
    issues.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.reason.cmp(&b.reason)));
    issues
}
