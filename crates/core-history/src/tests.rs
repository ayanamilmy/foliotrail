use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::*;

type TestResult = Result<(), Box<dyn Error>>;

struct Fixture {
    _tmp: TempDir,
    root: PathBuf,
    data: PathBuf,
}

impl Fixture {
    fn new() -> Result<Self, Box<dyn Error>> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().join("watched");
        let data = tmp.path().join("history");
        fs::create_dir_all(&root)?;
        Ok(Self {
            _tmp: tmp,
            root,
            data,
        })
    }

    fn open(&self) -> Result<HistoryStore, HistoryError> {
        HistoryStore::open(&self.root, &self.data)
    }
}

fn write(root: &Path, rel: &str, bytes: &[u8]) -> Result<(), Box<dyn Error>> {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, bytes)?;
    Ok(())
}

fn read(root: &Path, rel: &str) -> Result<String, Box<dyn Error>> {
    Ok(fs::read_to_string(root.join(rel))?)
}

fn names(names: &FolderPreview) -> Vec<&str> {
    names
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect()
}

#[test]
fn initial_snapshot_dedups_identical_files_and_tracks_real_disk_usage() -> TestResult {
    let fx = Fixture::new()?;
    let big_a = vec![b'a'; 64 * 1024];
    let big_b = vec![b'b'; 64 * 1024];
    write(&fx.root, "a.bin", &big_a)?;
    write(&fx.root, "b.bin", &big_a)?;
    write(&fx.root, "notes/c.txt", b"c")?;

    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    assert_eq!(initial.kind, SnapshotKind::Initial);
    assert!(initial.parents.is_empty());
    let branches = store.list_branches()?;
    assert_eq!(branches.len(), 1);
    assert_eq!(branches[0].kind, BranchKind::Main);
    assert_eq!(store.current_tip()?, Some(initial.id));

    let stats = store.storage_stats()?;
    assert_eq!(stats.snapshot_count, 1);
    assert_eq!(stats.content_bytes, 64 * 1024 + 1);
    assert!(stats.total_disk_bytes > stats.content_bytes);
    assert!(stats.metadata_bytes > 0);

    write(&fx.root, "b.bin", &big_b)?;
    write(&fx.root, "notes/d.txt", b"done")?;
    let outcome = store.record(RecordOptions::default())?;
    assert!(outcome.created);
    assert_eq!(outcome.snapshot.parents, vec![initial.id]);
    assert_eq!(outcome.snapshot.kind, SnapshotKind::Change);
    assert_eq!(outcome.summary.modified, 1);
    assert_eq!(outcome.summary.added, 1);
    assert_eq!(outcome.summary.removed, 0);

    let after = store.storage_stats()?;
    assert_eq!(after.snapshot_count, 2);
    assert_eq!(after.content_bytes, 2 * 64 * 1024 + 5);
    assert!(after.logical_bytes > after.content_bytes);
    assert!(after.saved_bytes >= 64 * 1024);

    let same = store.record(RecordOptions::default())?;
    assert!(!same.created);
    assert_eq!(same.snapshot.id, outcome.snapshot.id);
    assert_eq!(store.list_snapshots()?.len(), 2);

    let preview = store.folder(initial.id, "notes")?;
    assert_eq!(names(&preview), vec!["c.txt"]);
    let current = store.folder(outcome.snapshot.id, "notes")?;
    assert_eq!(names(&current), vec!["c.txt", "d.txt"]);
    let root_view = store.folder(outcome.snapshot.id, "")?;
    assert!(names(&root_view).contains(&"a.bin"));
    assert_eq!(read(&fx.root, "notes/d.txt")?, "done");
    Ok(())
}

#[test]
fn rename_and_edit_detection_reports_files_not_directory_noise() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "notes.txt", b"same-content")?;
    write(&fx.root, "photos/sunset.jpg", b"image-bytes")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;

    fs::rename(fx.root.join("notes.txt"), fx.root.join("archive.txt"))?;
    fs::rename(fx.root.join("photos"), fx.root.join("trips"))?;
    let outcome = store.record(RecordOptions::default())?;
    assert!(outcome.created);
    assert_eq!(outcome.summary.renamed, 2);
    assert_eq!(outcome.summary.added, 0);
    assert_eq!(outcome.summary.removed, 0);
    assert_eq!(outcome.summary.modified, 0);

    let (changes, _) = store.diff(initial.id, outcome.snapshot.id)?;
    assert_eq!(changes.len(), 2);
    assert!(changes
        .iter()
        .all(|change| change.kind == ChangeKind::Renamed));
    assert!(changes.iter().any(
        |change| change.from_path.as_deref() == Some("photos/sunset.jpg")
            && change.path == "trips/sunset.jpg"
    ));

    write(&fx.root, "archive.txt", b"edited!")?;
    let edited = store.record(RecordOptions::default())?;
    assert_eq!(edited.summary.modified, 1);
    assert_eq!(edited.summary.added, 0);
    assert_eq!(edited.summary.removed, 0);
    Ok(())
}

#[test]
fn preview_is_read_only_and_rejects_unsafe_paths() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "report.txt", b"first")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "report.txt", b"changed on disk")?;
    write(&fx.root, "untracked.txt", b"not yet saved")?;

    let preview = store.folder(initial.id, "")?;
    let report = preview
        .entries
        .iter()
        .find(|entry| entry.name == "report.txt")
        .ok_or(HistoryError::Invalid("preview entry missing".into()))?;
    assert_eq!(report.size, 5);
    assert_eq!(read(&fx.root, "report.txt")?, "changed on disk");
    assert!(!names(&preview).contains(&"untracked.txt"));

    assert!(matches!(
        store.folder(initial.id, "../outside"),
        Err(HistoryError::Invalid(_))
    ));
    assert!(matches!(
        store.folder(initial.id, "C:/Windows"),
        Err(HistoryError::Invalid(_))
    ));
    assert!(matches!(
        store.folder(initial.id, "missing"),
        Err(HistoryError::NotFound(_))
    ));
    Ok(())
}

#[test]
fn restore_creates_automatic_point_and_the_restore_itself_can_be_undone() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "report.txt", b"version one")?;
    write(&fx.root, "keep.txt", b"stay")?;
    write(&fx.root, "old_only.txt", b"keep me in history")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    let main_id = store
        .active_branch()?
        .ok_or(HistoryError::Invalid("missing active branch".into()))?
        .id;

    write(&fx.root, "report.txt", b"version two")?;
    write(&fx.root, "new.txt", b"fresh")?;
    fs::remove_file(fx.root.join("old_only.txt"))?;
    let changed = store.record(RecordOptions::default())?;
    assert_eq!(changed.summary.modified, 1);
    assert_eq!(changed.summary.added, 1);
    assert_eq!(changed.summary.removed, 1);

    write(&fx.root, "report.txt", b"unsaved live draft")?;
    let plan = store.plan_restore(initial.id)?;
    assert_eq!(plan.summary.modified, 1);
    assert_eq!(plan.summary.added, 1);
    assert_eq!(plan.summary.removed, 1);
    assert!(plan
        .changes
        .iter()
        .any(|change| change.path == "report.txt"));
    assert_eq!(read(&fx.root, "report.txt")?, "unsaved live draft");

    let restored = store.restore_snapshot(initial.id)?;
    assert_eq!(restored.snapshot.kind, SnapshotKind::Restore);
    assert_eq!(restored.snapshot.parents, vec![initial.id]);
    assert_eq!(restored.snapshot.restored_from, Some(initial.id));
    assert_eq!(restored.undo_point.kind, SnapshotKind::AutoRestorePoint);
    assert_eq!(restored.snapshot.auto_point, Some(restored.undo_point.id));
    assert_eq!(restored.branch.kind, BranchKind::Alternative);
    assert_ne!(restored.branch.id, main_id);
    assert_eq!(
        store.active_branch()?.map(|branch| branch.id),
        Some(restored.branch.id)
    );

    assert_eq!(read(&fx.root, "report.txt")?, "version one");
    assert_eq!(read(&fx.root, "keep.txt")?, "stay");
    assert_eq!(read(&fx.root, "old_only.txt")?, "keep me in history");
    assert!(!fx.root.join("new.txt").exists());
    let branches = store.list_branches()?;
    assert_eq!(branches.len(), 2);
    let old_main = branches
        .iter()
        .find(|branch| branch.id == main_id)
        .ok_or(HistoryError::Invalid("old main branch missing".into()))?;
    assert_eq!(old_main.tip, restored.undo_point.id);
    let undo_view = store.folder(restored.undo_point.id, "")?;
    assert!(names(&undo_view).contains(&"new.txt"));
    assert!(names(&undo_view).contains(&"report.txt"));

    let undo = store.restore_snapshot(restored.undo_point.id)?;
    assert_eq!(undo.branch.id, main_id);
    assert_eq!(undo.branch.kind, BranchKind::Main);
    assert_eq!(undo.snapshot.kind, SnapshotKind::Restore);
    assert_eq!(read(&fx.root, "report.txt")?, "unsaved live draft");
    assert_eq!(read(&fx.root, "new.txt")?, "fresh");
    assert!(!fx.root.join("old_only.txt").exists());
    assert_eq!(store.list_branches()?.len(), 2);
    Ok(())
}

#[test]
fn restore_rolls_back_previous_files_when_a_content_object_is_missing() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"original one")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    let initial_tree = store.tree_of(initial.id)?;
    let original_blob = initial_tree
        .entries
        .get("a.txt")
        .and_then(|entry| entry.blob.clone())
        .ok_or(HistoryError::Invalid("missing original blob".into()))?;
    write(&fx.root, "a.txt", b"current two")?;
    let current = store.record(RecordOptions::default())?;
    assert!(current.created);

    let prefix = &original_blob[..2];
    let object = store
        .data_dir()
        .join("objects")
        .join(prefix)
        .join(&original_blob[2..]);
    crate::faults::inject_run("write.before_materialize:a.txt", move || {
        let _ = fs::remove_file(object);
    });

    let err = store.restore_snapshot(initial.id);
    assert!(
        err.is_err(),
        "restore should fail when its saved content is missing"
    );
    assert_eq!(read(&fx.root, "a.txt")?, "current two");
    let tip_id = store.current_tip()?.ok_or(HistoryError::Invalid(
        "missing tip after failed restore".into(),
    ))?;
    let tip = store
        .snapshot(tip_id)?
        .ok_or(HistoryError::Invalid("missing tip snapshot".into()))?;
    assert_eq!(tip.kind, SnapshotKind::AutoRestorePoint);
    assert_eq!(tip.tree, current.snapshot.tree);
    let leftovers: Vec<_> = fs::read_dir(&fx.root)?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .contains(".foliotrail-history-")
        })
        .collect();
    assert!(
        leftovers.is_empty(),
        "temporary restore files must be cleaned up"
    );

    write(&fx.root, "after.txt", b"still usable")?;
    let next = store.record(RecordOptions::default())?;
    assert!(
        next.created,
        "store must stay usable after a failed restore"
    );
    Ok(())
}

#[test]
fn merge_surfaces_conflicts_before_writing_and_records_both_parents() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "common.txt", b"common")?;
    write(&fx.root, "ours.txt", b"ours base")?;
    write(&fx.root, "theirs.txt", b"theirs base")?;
    write(&fx.root, "conflict.txt", b"base")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;

    write(&fx.root, "ours.txt", b"main change")?;
    write(&fx.root, "conflict.txt", b"main version")?;
    let main_change = store.record(RecordOptions::default())?;
    let main_id = store
        .active_branch()?
        .ok_or(HistoryError::Invalid("missing main branch".into()))?
        .id;

    let first_restore = store.restore_snapshot(initial.id)?;
    write(&fx.root, "theirs.txt", b"other change")?;
    write(&fx.root, "conflict.txt", b"other version")?;
    let other_change = store.record(RecordOptions::default())?;

    let back = store.restore_snapshot(first_restore.undo_point.id)?;
    assert_eq!(back.branch.id, main_id);
    assert_eq!(read(&fx.root, "ours.txt")?, "main change");
    assert_eq!(read(&fx.root, "conflict.txt")?, "main version");

    let plan = store.plan_merge(other_change.snapshot.id)?;
    assert_eq!(plan.base, Some(initial.id));
    assert_eq!(plan.conflicts.len(), 1);
    assert_eq!(plan.conflicts[0].path, "conflict.txt");
    assert_eq!(plan.summary.added, 0);
    assert_eq!(plan.summary.modified, 1);
    assert!(!plan.is_noop);
    let before = store.list_snapshots()?.len();
    assert!(matches!(
        store.execute_merge(other_change.snapshot.id, MergePolicy::RequireClean),
        Err(HistoryError::ConflictingMerge(1))
    ));
    assert_eq!(store.list_snapshots()?.len(), before);
    assert_eq!(read(&fx.root, "conflict.txt")?, "main version");
    assert_eq!(read(&fx.root, "theirs.txt")?, "theirs base");

    let merged = store.execute_merge(other_change.snapshot.id, MergePolicy::PreferOther)?;
    assert_eq!(merged.snapshot.kind, SnapshotKind::Merge);
    assert_eq!(
        merged.snapshot.parents,
        vec![merged.undo_point.id, other_change.snapshot.id]
    );
    assert_eq!(merged.conflicts_resolved, 1);
    assert_eq!(merged.snapshot.auto_point, Some(merged.undo_point.id));
    assert_eq!(read(&fx.root, "common.txt")?, "common");
    assert_eq!(read(&fx.root, "ours.txt")?, "main change");
    assert_eq!(read(&fx.root, "theirs.txt")?, "other change");
    assert_eq!(read(&fx.root, "conflict.txt")?, "other version");
    assert_eq!(
        store.merge_base(merged.snapshot.id, other_change.snapshot.id)?,
        Some(other_change.snapshot.id)
    );

    let undo = store.restore_snapshot(merged.undo_point.id)?;
    assert_eq!(read(&fx.root, "conflict.txt")?, "main version");
    assert_eq!(read(&fx.root, "theirs.txt")?, "theirs base");
    assert_eq!(
        store.merge_base(undo.snapshot.id, main_change.snapshot.id)?,
        Some(main_change.snapshot.id)
    );
    Ok(())
}

#[test]
fn garbage_collection_keeps_undo_references_then_reclaims_after_links_are_forgotten() -> TestResult
{
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"base")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    let main_id = store
        .active_branch()?
        .ok_or(HistoryError::Invalid("missing main branch".into()))?
        .id;

    write(&fx.root, "a.txt", b"main state")?;
    let main_change = store.record(RecordOptions::default())?;
    let unused_branch = store.create_branch(main_change.snapshot.id, Some("unused"), None)?;

    let first_restore = store.restore_snapshot(initial.id)?;
    let abandoned_branch = first_restore.branch.id;
    write(&fx.root, "alt-only.bin", &vec![b'z'; 32 * 1024])?;
    let abandoned = store.record(RecordOptions::default())?;
    assert!(abandoned.created);

    let back = store.restore_snapshot(first_restore.undo_point.id)?;
    assert_eq!(back.branch.id, main_id);
    store.delete_branch(unused_branch.id)?;
    store.delete_branch(abandoned_branch)?;
    let before_cleanup = store.storage_stats()?;
    let before_snapshots = store.list_snapshots()?.len();
    assert!(before_cleanup.blob_count >= 3);

    // The new safety rule: branches and pins are roots, and every reachable snapshot's undo /
    // restore / merge references are marked as well. Deleting a plan must not break an undo
    // button that the active state still exposes.
    let preview = store.gc_preview()?;
    assert_eq!(preview.obsolete_snapshots, 0);
    assert_eq!(preview.obsolete_blobs, 0);
    assert_eq!(preview.cleared_undo_links, 0);
    let report = store.garbage_collect()?;
    assert_eq!(report.removed_snapshots, 0);
    assert_eq!(report.removed_blobs, 0);
    assert_eq!(report.cleared_undo_links, 0);
    assert_eq!(store.list_snapshots()?.len(), before_snapshots);
    let active = store
        .active_branch()?
        .ok_or(HistoryError::Invalid("missing active branch".into()))?;
    let tip = store
        .snapshot(active.tip)?
        .ok_or(HistoryError::Invalid("missing tip".into()))?;
    let undo_target = tip
        .auto_point
        .ok_or(HistoryError::Invalid("undo link was cleared".into()))?;
    assert!(store.snapshot(undo_target)?.is_some());
    assert!(store.snapshot(abandoned.snapshot.id)?.is_some());

    // The user explicitly opts into forgetting undo links in the cleanup confirmation.
    // Without any reference, the old abandoned snapshots and their unique blob are reclaimed.
    let preview = store.gc_preview_with(true)?;
    assert!(preview.obsolete_snapshots >= 2);
    assert!(preview.obsolete_blobs >= 1);
    assert!(preview.cleared_undo_links >= 1);
    assert!(preview.reclaimable_bytes >= 32 * 1024);
    let report = store.garbage_collect_with(true)?;
    assert!(report.removed_snapshots >= 2);
    assert!(report.removed_blobs >= 1);
    assert_eq!(report.cleared_undo_links, preview.cleared_undo_links);
    assert!(report.freed_bytes > 0);
    assert_eq!(preview.obsolete_snapshots, report.removed_snapshots);
    assert_eq!(preview.obsolete_blobs, report.removed_blobs);
    let after_gc = store.storage_stats()?;
    assert!(after_gc.snapshot_count < before_snapshots);
    assert!(after_gc.total_disk_bytes < before_cleanup.total_disk_bytes);
    let active = store
        .active_branch()?
        .ok_or(HistoryError::Invalid("missing active branch".into()))?;
    let tip = store
        .snapshot(active.tip)?
        .ok_or(HistoryError::Invalid("missing tip".into()))?;
    assert_eq!(tip.auto_point, None);
    assert!(matches!(
        store.restore_snapshot(abandoned.snapshot.id),
        Err(HistoryError::NotFound(_))
    ));
    assert_eq!(read(&fx.root, "a.txt")?, "main state");
    assert!(!fx.root.join("alt-only.bin").exists());
    Ok(())
}

#[test]
fn legacy_interrupted_restore_is_preserved_for_explicit_recovery() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"original")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "a.txt", b"committed second state")?;
    write(&fx.root, "second.txt", b"present")?;
    let second = store.record(RecordOptions::default())?;
    assert_eq!(second.snapshot.parents, vec![initial.id]);

    store.simulate_interrupted_apply(second.snapshot.id)?;
    write(&fx.root, "a.txt", b"half-restored garbage")?;
    write(&fx.root, "partial.txt", b"unsafe partial result")?;
    fs::remove_file(fx.root.join("second.txt"))?;
    drop(store);

    let mut reopened = fx.open()?;
    assert_eq!(read(&fx.root, "a.txt")?, "half-restored garbage");
    assert_eq!(read(&fx.root, "partial.txt")?, "unsafe partial result");
    assert!(!fx.root.join("second.txt").exists());
    assert_eq!(reopened.current_tip()?, Some(second.snapshot.id));
    let view = reopened
        .pending_recovery()?
        .ok_or(HistoryError::Invalid("legacy recovery view missing".into()))?;
    assert_eq!(view.transaction_id, "legacy");
    assert!(view
        .ambiguous
        .iter()
        .any(|item| item.contains("no per-step identity journal")));
    assert!(matches!(
        reopened.retry_recovery(),
        Err(HistoryError::RecoveryRequired { .. })
    ));
    assert!(reopened.record(RecordOptions::default()).is_err());
    let accepted = reopened.accept_recovery_current()?;
    assert_eq!(accepted.kind, SnapshotKind::Change);
    assert!(reopened.pending_recovery()?.is_none());
    assert_eq!(read(&fx.root, "a.txt")?, "half-restored garbage");
    assert_eq!(read(&fx.root, "partial.txt")?, "unsafe partial result");
    let next = reopened.record(RecordOptions::default())?;
    assert!(!next.created, "accepted live state was saved");
    Ok(())
}
