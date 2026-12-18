//! P0 adversarial regressions. These start as RED tests against the first File History
//! implementation; keep them as permanent safety proofs after the fixes.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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

fn read(root: &Path, rel: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    Ok(fs::read(root.join(rel))?)
}

fn set_mtime(path: &Path, time: SystemTime) -> Result<(), Box<dyn Error>> {
    let file = fs::OpenOptions::new().write(true).open(path)?;
    file.set_modified(time)?;
    Ok(())
}

fn rewrite_same_size_and_mtime(
    root: &Path,
    rel: &str,
    new_bytes: &[u8],
) -> Result<SystemTime, Box<dyn Error>> {
    let path = root.join(rel);
    let before = fs::metadata(&path)?.modified()?;
    fs::write(&path, new_bytes)?;
    set_mtime(&path, before)?;
    assert_eq!(fs::metadata(&path)?.modified()?, before);
    Ok(before)
}

fn blob_file_of(entry: &TreeEntry) -> Result<String, Box<dyn Error>> {
    entry
        .blob
        .clone()
        .ok_or_else(|| "tree entry has no content address".into())
}

#[test]
fn p0_same_size_same_mtime_rewrite_creates_new_saved_record() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "report.txt", b"AAAA")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    let initial_blob = blob_file_of(
        store
            .tree_of(initial.id)?
            .entry("report.txt")
            .ok_or("initial entry missing")?,
    )?;
    let mtime = rewrite_same_size_and_mtime(&fx.root, "report.txt", b"BBBB")?;

    let outcome = store.record(RecordOptions::default())?;
    assert!(
        outcome.created,
        "same-size same-mtime rewrite was hidden by the stat cache (mtime {mtime:?})"
    );
    let tree = store.tree_of(outcome.snapshot.id)?;
    let blob = blob_file_of(
        tree.entry("report.txt")
            .ok_or("rewritten file missing from new manifest")?,
    )?;
    assert_eq!(blob, tree::sha256_hex(b"BBBB"));
    assert_ne!(blob, initial_blob);
    Ok(())
}

#[test]
fn p0_restore_to_older_content_with_same_size_and_mtime_is_not_a_noop() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "report.txt", b"AAAA")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    let _ = rewrite_same_size_and_mtime(&fx.root, "report.txt", b"BBBB")?;

    let outcome = store.restore_snapshot(initial.id);
    assert!(
        outcome.is_ok(),
        "restore refused or failed to notice a same-size same-mtime overwrite: {outcome:?}"
    );
    assert_eq!(read(&fx.root, "report.txt")?, b"AAAA");
    Ok(())
}

#[test]
fn p0_same_path_replaced_file_has_distinct_identity_and_new_content() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "report.txt", b"1111")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    let original_mtime = fs::metadata(fx.root.join("report.txt"))?.modified()?;
    let original_blob = blob_file_of(
        store
            .tree_of(initial.id)?
            .entry("report.txt")
            .ok_or("original entry missing")?,
    )?;

    fs::rename(fx.root.join("report.txt"), fx.root.join("displaced.txt"))?;
    write(&fx.root, "report.txt", b"2222")?;
    set_mtime(&fx.root.join("report.txt"), original_mtime)?;

    let outcome = store.record(RecordOptions::default())?;
    assert!(outcome.created, "replacement by a new file was hidden");
    let tree = store.tree_of(outcome.snapshot.id)?;
    let current = tree.entry("report.txt").ok_or("replacement missing")?;
    assert_eq!(blob_file_of(current)?, tree::sha256_hex(b"2222"));
    assert_ne!(blob_file_of(current)?, original_blob);
    let displaced = tree
        .entry("displaced.txt")
        .ok_or("renamed original disappeared from manifest")?;
    assert_eq!(blob_file_of(displaced)?, original_blob);
    #[cfg(windows)]
    {
        let old = store
            .tree_of(initial.id)?
            .entry("report.txt")
            .and_then(|entry| entry.file_id.clone());
        assert!(
            old.is_some() && current.file_id.is_some() && old != current.file_id,
            "Windows snapshots need real volume/file-index identity (old {old:?}, new {:?})",
            current.file_id
        );
        assert_ne!(
            displaced.file_id, current.file_id,
            "the renamed original and the new file must keep distinct identities"
        );
    }
    Ok(())
}

#[test]
fn p0_corrupt_content_object_is_rejected_before_any_restore_write() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "report.txt", b"AAAA")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    let initial_blob = blob_file_of(
        store
            .tree_of(initial.id)?
            .entry("report.txt")
            .ok_or("initial entry missing")?,
    )?;
    write(&fx.root, "report.txt", b"BBBB")?;
    let changed = store.record(RecordOptions::default())?;
    assert!(
        changed.created,
        "setup requires the second state to be saved"
    );

    let prefix = &initial_blob[..2];
    let object = store
        .data_dir()
        .join("objects")
        .join(prefix)
        .join(&initial_blob[2..]);
    fs::write(&object, b"EVIL")?;

    let result = store.restore_snapshot(initial.id);
    assert!(
        result.is_err(),
        "a corrupt content object must never be materialized as a successful restore"
    );
    assert_eq!(
        read(&fx.root, "report.txt")?,
        b"BBBB",
        "live data must survive a corrupt-object restore attempt"
    );
    Ok(())
}

#[test]
fn p0_reopen_after_crash_keeps_files_written_after_the_crash() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "report.txt", b"committed")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "report.txt", b"committed second")?;
    write(&fx.root, "second.txt", b"present")?;
    let second = store.record(RecordOptions::default())?;
    assert_ne!(initial.id, second.snapshot.id);

    store.simulate_interrupted_apply(second.snapshot.id)?;
    // These are user files written after the process would have crashed. They were never
    // part of the interrupted transaction and must not be treated as transaction garbage.
    write(&fx.root, "user_new.txt", b"written after the crash")?;
    write(&fx.root, "report.txt", b"user edited after crash")?;
    drop(store);

    let reopened = fx.open()?;
    assert_eq!(
        read(&fx.root, "user_new.txt")?,
        b"written after the crash",
        "reopening history must not delete a file created after the crash"
    );
    assert_eq!(
        read(&fx.root, "report.txt")?,
        b"user edited after crash",
        "reopening history must not overwrite a post-crash user edit"
    );
    let _ = reopened;
    Ok(())
}

#[test]
fn p0_rollback_failure_keeps_backup_reports_both_errors_and_blocks_gc() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"old")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "a.txt", b"new current")?;
    let current = store.record(RecordOptions::default())?;
    assert!(current.created);

    crate::faults::inject_error("write.before_materialize:a.txt", "simulated disk full");
    crate::faults::inject_error("rollback.restore_backup:a.txt", "simulated rollback lock");
    let err = match store.restore_snapshot(initial.id) {
        Ok(_) => return Err("restore unexpectedly succeeded".into()),
        Err(err) => err,
    };
    let (primary, rollback_detail, backup_dir) = match err {
        HistoryError::RollbackFailed {
            primary,
            rollback,
            backup,
        } => (primary, rollback, backup),
        other => return Err(format!("expected RollbackFailed, got {other:?}").into()),
    };
    assert!(primary.contains("simulated disk full"), "{primary}");
    assert!(
        rollback_detail.contains("simulated rollback lock"),
        "{rollback_detail}"
    );
    let backup = PathBuf::from(&backup_dir);
    assert_eq!(
        fs::read(backup.join("a.txt"))?,
        b"new current",
        "the moved original must stay in the kept backup"
    );
    assert!(!fx.root.join("a.txt").exists());
    let tip = store
        .snapshot(store.current_tip()?.ok_or("missing tip")?)?
        .ok_or("missing tip snapshot")?;
    assert_eq!(tip.kind, SnapshotKind::AutoRestorePoint);
    assert_eq!(tip.tree, current.snapshot.tree);

    let view = store.pending_recovery()?.ok_or("pending recovery view")?;
    assert_eq!(view.phase, "recovery_required");
    assert!(view
        .errors
        .iter()
        .any(|item| item.contains("rollback lock")));
    assert!(matches!(
        store.gc_preview(),
        Err(HistoryError::RecoveryRequired { .. })
    ));
    assert!(matches!(
        store.garbage_collect(),
        Err(HistoryError::RecoveryRequired { .. })
    ));
    assert!(matches!(
        store.record(RecordOptions::default()),
        Err(HistoryError::RecoveryRequired { .. })
    ));
    drop(store);

    let mut reopened = fx.open()?;
    assert!(reopened.pending_recovery()?.is_some());
    assert!(backup.join("a.txt").exists());
    let remaining = reopened.retry_recovery()?;
    assert!(
        remaining.is_none(),
        "retry should resolve once lock is gone"
    );
    assert_eq!(read(&fx.root, "a.txt")?, b"new current");
    assert!(!backup.exists());
    write(&fx.root, "after.txt", b"usable")?;
    assert!(reopened.record(RecordOptions::default())?.created);
    Ok(())
}

#[test]
fn p0_journaled_crash_restart_keeps_post_crash_new_files_and_edits() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "old.txt", b"original")?;
    write(&fx.root, "keep.txt", b"keep")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "old.txt", b"current")?;
    write(&fx.root, "extra.txt", b"extra")?;
    let current = store.record(RecordOptions::default())?;
    assert!(current.created);

    crate::faults::inject_run("apply.after_op:extra.txt", || {
        std::panic::resume_unwind(Box::new("simulated process death after op 0"));
    });
    let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        store.restore_snapshot(initial.id)
    }));
    assert!(crashed.is_err(), "fault must interrupt before cleanup");
    assert!(store.pending_recovery()?.is_some());
    drop(store);

    // Written by the user after the crash. It was never an operation in the transaction.
    write(&fx.root, "user_new.txt", b"written after crash")?;
    write(&fx.root, "old.txt", b"user edited after crash")?;
    let mut reopened = fx.open()?;
    assert!(reopened.pending_recovery()?.is_none());
    assert_eq!(read(&fx.root, "user_new.txt")?, b"written after crash");
    assert_eq!(read(&fx.root, "old.txt")?, b"user edited after crash");
    assert_eq!(read(&fx.root, "extra.txt")?, b"extra");
    assert_eq!(read(&fx.root, "keep.txt")?, b"keep");
    assert!(reopened.record(RecordOptions::default())?.created);
    Ok(())
}

#[test]
fn p0_crash_ambiguity_is_preserved_exported_and_explicitly_accepted() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"old")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "a.txt", b"current")?;
    let current = store.record(RecordOptions::default())?;
    assert!(current.created);

    crate::faults::inject_run("apply.after_op:a.txt", || {
        std::panic::resume_unwind(Box::new("simulated crash after backing up a.txt"));
    });
    let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        store.restore_snapshot(initial.id)
    }));
    assert!(crashed.is_err());
    assert!(!fx.root.join("a.txt").exists());
    drop(store);

    write(&fx.root, "a.txt", b"new user content")?;
    let mut reopened = fx.open()?;
    let view = reopened
        .pending_recovery()?
        .ok_or("ambiguous recovery view")?;
    assert_eq!(view.phase, "recovery_required");
    assert_eq!(read(&fx.root, "a.txt")?, b"new user content");
    let backup = PathBuf::from(&view.backup_dir);
    assert_eq!(fs::read(backup.join("a.txt"))?, b"current");
    assert!(view
        .ambiguous
        .iter()
        .any(|item| item.contains("newer or changed data")));
    assert!(view
        .retained
        .iter()
        .any(|item| item.path == "a.txt" && item.backup_available && item.current_present));

    let bundle = fx.root.parent().ok_or("root has no parent")?.join("bundle");
    let export = reopened.export_recovery_bundle(&bundle)?;
    assert_eq!(fs::read(bundle.join("original").join("a.txt"))?, b"current");
    assert_eq!(
        fs::read(bundle.join("current").join("a.txt"))?,
        b"new user content"
    );
    assert!(Path::new(&export.manifest).exists());
    assert!(export.original_files >= 1 && export.current_files >= 1);
    assert_eq!(read(&fx.root, "a.txt")?, b"new user content");

    let accepted = reopened.accept_recovery_current()?;
    assert_eq!(accepted.kind, SnapshotKind::Change);
    assert!(reopened.pending_recovery()?.is_none());
    assert_eq!(read(&fx.root, "a.txt")?, b"new user content");
    let next = reopened.record(RecordOptions::default())?;
    assert!(!next.created);
    Ok(())
}

#[test]
fn p0_stale_plan_is_rejected_until_impact_is_previewed_again() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"AAAA")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "a.txt", b"BBBB")?;
    let current = store.record(RecordOptions::default())?;
    assert!(current.created);

    let plan = store.plan_restore(initial.id)?;
    write(&fx.root, "surprise.txt", b"new after preview")?;
    let before = store.list_snapshots()?.len();
    assert!(matches!(
        store.execute_restore_plan(&plan.plan_token),
        Err(HistoryError::StalePlan(_))
    ));
    assert_eq!(read(&fx.root, "a.txt")?, b"BBBB");
    assert_eq!(read(&fx.root, "surprise.txt")?, b"new after preview");
    assert_eq!(store.list_snapshots()?.len(), before);
    assert_eq!(store.current_tip()?, Some(current.snapshot.id));
    assert!(store.pending_recovery()?.is_none());

    let fresh = store.plan_restore(initial.id)?;
    let token = fresh.plan_token.clone();
    assert!(fresh
        .changes
        .iter()
        .any(|change| change.path == "surprise.txt"));
    let outcome = store.execute_restore_plan(&token)?;
    assert_eq!(outcome.restored_from, initial.id);
    assert_eq!(read(&fx.root, "a.txt")?, b"AAAA");
    assert!(!fx.root.join("surprise.txt").exists());
    assert!(matches!(
        store.execute_restore_plan(&token),
        Err(HistoryError::StalePlan(_))
    ));
    Ok(())
}

#[test]
fn p0_cancel_and_disk_full_leave_originals_intact_and_no_pending() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"old")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "a.txt", b"current")?;
    assert!(store.record(RecordOptions::default())?.created);

    crate::faults::inject_cancel("write.before_materialize:a.txt");
    let err = match store.restore_snapshot(initial.id) {
        Ok(_) => return Err("cancelled restore unexpectedly succeeded".into()),
        Err(err) => err,
    };
    assert!(matches!(err, HistoryError::Cancelled), "{err:?}");
    assert_eq!(read(&fx.root, "a.txt")?, b"current");
    assert!(store.pending_recovery()?.is_none());

    let plan = store.plan_restore(initial.id)?;
    let dst = fx.root.canonicalize()?.join("a.txt");
    crate::faults::inject_error(
        format!("write.after_copy:{}", dst.display()),
        "No space left on device",
    );
    let err = match store.execute_restore_plan(&plan.plan_token) {
        Ok(_) => return Err("full-disk restore unexpectedly succeeded".into()),
        Err(err) => err,
    };
    assert!(err.to_string().contains("No space left"), "{err}");
    assert_eq!(read(&fx.root, "a.txt")?, b"current");
    assert!(store.pending_recovery()?.is_none());
    let leftovers: Vec<_> = fs::read_dir(&fx.root)?
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .contains(".foliotrail-history-")
        })
        .collect();
    assert!(leftovers.is_empty());
    assert!(!store.record(RecordOptions::default())?.created);
    Ok(())
}

#[test]
fn p0_cross_volume_copy_failure_keeps_original_and_clears_pending() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"old")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "a.txt", b"current")?;
    assert!(store.record(RecordOptions::default())?.created);
    let plan = store.plan_restore(initial.id)?;
    let backup_dst = store
        .data_dir()
        .join("recovery")
        .join(&plan.plan_token)
        .join("backup")
        .join("a.txt");
    crate::faults::force_cross_volume(true);
    crate::faults::inject_error(
        format!("move.cross_volume.after_copy:{}", backup_dst.display()),
        "simulated cross-volume failure",
    );
    let result = store.execute_restore_plan(&plan.plan_token);
    crate::faults::force_cross_volume(false);
    assert!(result.is_err());
    assert_eq!(read(&fx.root, "a.txt")?, b"current");
    assert!(store.pending_recovery()?.is_none());
    assert!(!store.record(RecordOptions::default())?.created);
    Ok(())
}

#[test]
fn p0_final_readback_detects_same_size_content_swap_without_target_cache() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"AAAA")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    let initial_mtime = fs::metadata(fx.root.join("a.txt"))?.modified()?;
    write(&fx.root, "a.txt", b"BBBB")?;
    assert!(store.record(RecordOptions::default())?.created);

    let target = fx.root.join("a.txt");
    crate::faults::inject_run("apply.after_all_ops", move || {
        let _ = fs::write(&target, b"CCCC");
        if let Ok(file) = fs::OpenOptions::new().write(true).open(&target) {
            let _ = file.set_modified(initial_mtime);
        }
    });
    let err = match store.restore_snapshot(initial.id) {
        Ok(_) => return Err("read-back corruption was not detected".into()),
        Err(err) => err,
    };
    assert!(
        matches!(err, HistoryError::RollbackFailed { .. }),
        "{err:?}"
    );
    assert_eq!(read(&fx.root, "a.txt")?, b"CCCC");
    let view = store.pending_recovery()?.ok_or("recovery required view")?;
    let backup = PathBuf::from(&view.backup_dir);
    assert_eq!(
        fs::read(backup.join("a.txt"))?,
        b"BBBB",
        "original must remain in backup while the changed file is kept for decision"
    );
    Ok(())
}

#[cfg(windows)]
#[test]
fn p0_exclusive_locked_file_blocks_restore_before_writes() -> TestResult {
    use std::os::windows::fs::OpenOptionsExt;
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"old")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "a.txt", b"current")?;
    assert!(store.record(RecordOptions::default())?.created);
    let plan = store.plan_restore(initial.id)?;
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(fx.root.join("a.txt"))?;
    let result = store.execute_restore_plan(&plan.plan_token);
    drop(locked);
    assert!(result.is_err(), "exclusive lock must block restore");
    assert_eq!(read(&fx.root, "a.txt")?, b"current");
    assert!(store.pending_recovery()?.is_none());
    Ok(())
}

#[test]
fn p0_insufficient_space_blocks_before_auto_point_or_any_write() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"old")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "a.txt", b"current longer content")?;
    assert!(store.record(RecordOptions::default())?.created);
    let plan = store.plan_restore(initial.id)?;
    assert!(plan.required_bytes > 0);
    assert!(plan.available_bytes.is_some());
    let snapshots_before = store.list_snapshots()?.len();
    crate::faults::set_free_space_override(Some(plan.required_bytes - 1));
    let result = store.execute_restore_plan(&plan.plan_token);
    crate::faults::set_free_space_override(None);
    assert!(matches!(
        result,
        Err(HistoryError::InsufficientSpace { .. })
    ));
    assert_eq!(read(&fx.root, "a.txt")?, b"current longer content");
    assert_eq!(store.list_snapshots()?.len(), snapshots_before);
    assert_eq!(store.current_tip()?, Some(plan.current_tip));
    assert!(store.pending_recovery()?.is_none());
    Ok(())
}

#[cfg(windows)]
#[test]
fn p0_unsupported_metadata_is_read_only_and_offers_no_destructive_replace() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"old")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "a.txt", b"newer")?;
    let original_permissions = fs::metadata(fx.root.join("a.txt"))?.permissions();
    let mut readonly_permissions = original_permissions.clone();
    readonly_permissions.set_readonly(true);
    fs::set_permissions(fx.root.join("a.txt"), readonly_permissions)?;
    assert!(store.record(RecordOptions::default())?.created);
    let plan = store.plan_restore(initial.id)?;
    assert!(
        plan.unknown_paths.iter().any(|issue| issue.path == "a.txt"),
        "unsupported attributes must appear in the preview's unknown list"
    );
    let snapshots_before = store.list_snapshots()?.len();
    let result = store.execute_restore_plan(&plan.plan_token);
    let export_dir = fx
        .root
        .parent()
        .ok_or("root has no parent")?
        .join("saved-old");
    let saved = store.save_snapshot_as(initial.id, &export_dir)?;
    assert_eq!(saved.files, 1);
    assert_eq!(fs::read(export_dir.join("a.txt"))?, b"old");
    assert_eq!(read(&fx.root, "a.txt")?, b"newer");
    fs::set_permissions(fx.root.join("a.txt"), original_permissions)?;
    assert!(matches!(result, Err(HistoryError::UnsupportedFidelity(_))));
    assert_eq!(read(&fx.root, "a.txt")?, b"newer");
    assert_eq!(store.list_snapshots()?.len(), snapshots_before);
    assert!(store.pending_recovery()?.is_none());
    Ok(())
}

#[test]
fn p0_selective_restore_changes_only_selected_file_and_undoes_as_a_whole() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"old A")?;
    write(&fx.root, "b.txt", b"old B")?;
    write(&fx.root, "keep.txt", b"unchanged")?;
    write(&fx.root, "nested/keep.txt", b"keep")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "a.txt", b"new A")?;
    write(&fx.root, "b.txt", b"new B")?;
    write(&fx.root, "added.txt", b"new file")?;
    let current = store.record(RecordOptions::default())?;
    assert!(current.created);

    let plan = store.plan_restore_selected(initial.id, &["a.txt".into()])?;
    assert_eq!(plan.scope, RestoreScope::Selected(vec!["a.txt".into()]));
    assert_eq!(plan.changes.len(), 1);
    assert_eq!(plan.changes[0].path, "a.txt");
    assert_eq!(plan.summary.total(), 1);
    let outcome = store.execute_restore_plan(&plan.plan_token)?;
    assert_eq!(read(&fx.root, "a.txt")?, b"old A");
    assert_eq!(read(&fx.root, "b.txt")?, b"new B");
    assert_eq!(read(&fx.root, "nested/keep.txt")?, b"keep");
    assert_eq!(read(&fx.root, "added.txt")?, b"new file");
    assert_eq!(outcome.restored_from, initial.id);
    assert_eq!(outcome.branch.id, plan.current_branch);
    assert_eq!(outcome.snapshot.kind, SnapshotKind::Restore);
    assert_eq!(outcome.snapshot.parents, vec![outcome.undo_point.id]);
    assert_eq!(outcome.snapshot.restored_from, Some(initial.id));
    assert_eq!(outcome.snapshot.auto_point, Some(outcome.undo_point.id));
    assert_eq!(store.current_tip()?, Some(outcome.snapshot.id));

    let undo = store.restore_snapshot(outcome.undo_point.id)?;
    assert_eq!(read(&fx.root, "a.txt")?, b"new A");
    assert_eq!(read(&fx.root, "b.txt")?, b"new B");
    assert_eq!(read(&fx.root, "added.txt")?, b"new file");
    assert_eq!(undo.restored_from, outcome.undo_point.id);
    Ok(())
}

#[test]
fn p0_selective_restore_rejects_folder_and_parent_conflicts_without_writes() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "photos/one.txt", b"saved photo")?;
    write(&fx.root, "box.txt", b"saved file")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    fs::remove_file(fx.root.join("photos").join("one.txt"))?;
    fs::remove_dir(fx.root.join("photos"))?;
    write(&fx.root, "photos", b"now a file")?;
    fs::remove_file(fx.root.join("box.txt"))?;
    write(&fx.root, "box.txt/child.txt", b"now a folder")?;
    let current = store.record(RecordOptions::default())?;
    assert!(current.created);
    let snapshots_before = store.list_snapshots()?.len();
    let live_before = store.tree_of(current.snapshot.id)?;

    for path in ["photos/one.txt", "box.txt", "missing.txt"] {
        let result = store.plan_restore_selected(initial.id, &[path.into()]);
        assert!(
            matches!(result, Err(HistoryError::Invalid(_))),
            "expected conflict/absence refusal for {path}, got {result:?}"
        );
    }
    assert_eq!(read(&fx.root, "photos")?, b"now a file");
    assert_eq!(read(&fx.root, "box.txt/child.txt")?, b"now a folder");
    assert_eq!(store.list_snapshots()?.len(), snapshots_before);
    assert_eq!(store.current_tip()?, Some(current.snapshot.id));
    assert_eq!(store.tree_of(current.snapshot.id)?, live_before);
    assert!(store.pending_recovery()?.is_none());
    Ok(())
}

#[test]
fn p0_selective_restore_stale_plan_and_noop_are_rejected() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"old A")?;
    write(&fx.root, "b.txt", b"old B")?;
    write(&fx.root, "keep.txt", b"unchanged")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "a.txt", b"new A")?;
    write(&fx.root, "b.txt", b"new B")?;
    assert!(store.record(RecordOptions::default())?.created);

    let noop = store.plan_restore_selected(initial.id, &["keep.txt".into()])?;
    assert!(noop.is_noop());
    assert!(matches!(
        store.execute_restore_plan(&noop.plan_token),
        Err(HistoryError::NoChanges)
    ));

    let plan = store.plan_restore_selected(initial.id, &["a.txt".into()])?;
    let snapshots_before = store.list_snapshots()?.len();
    write(&fx.root, "b.txt", b"edited elsewhere after preview")?;
    assert!(matches!(
        store.execute_restore_plan(&plan.plan_token),
        Err(HistoryError::StalePlan(_))
    ));
    assert_eq!(read(&fx.root, "a.txt")?, b"new A");
    assert_eq!(read(&fx.root, "b.txt")?, b"edited elsewhere after preview");
    assert_eq!(store.list_snapshots()?.len(), snapshots_before);
    assert!(store.pending_recovery()?.is_none());

    let fresh = store.plan_restore_selected(initial.id, &["a.txt".into()])?;
    store.execute_restore_plan(&fresh.plan_token)?;
    assert_eq!(read(&fx.root, "a.txt")?, b"old A");
    assert_eq!(read(&fx.root, "b.txt")?, b"edited elsewhere after preview");
    Ok(())
}

#[cfg(windows)]
#[test]
fn p0_selective_restore_ignores_unknown_metadata_outside_selection() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"old A")?;
    write(&fx.root, "other.txt", b"untouched")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "a.txt", b"new A")?;
    let original_permissions = fs::metadata(fx.root.join("other.txt"))?.permissions();
    let mut readonly = original_permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(fx.root.join("other.txt"), readonly)?;
    assert!(store.record(RecordOptions::default())?.created);

    let whole = store.plan_restore(initial.id)?;
    assert_eq!(
        whole
            .unknown_paths
            .iter()
            .filter(|issue| issue.path == "other.txt")
            .count(),
        1
    );
    let plan = store.plan_restore_selected(initial.id, &["a.txt".into()])?;
    assert!(
        plan.unknown_paths.is_empty(),
        "unselected unsupported metadata must not block a single-file recover: {:?}",
        plan.unknown_paths
    );
    let result = store.execute_restore_plan(&plan.plan_token);
    assert_eq!(read(&fx.root, "a.txt")?, b"old A");
    assert_eq!(read(&fx.root, "other.txt")?, b"untouched");
    fs::set_permissions(fx.root.join("other.txt"), original_permissions)?;
    result?;
    Ok(())
}

#[cfg(windows)]
#[test]
fn p0_selective_restore_blocks_when_selected_file_has_unknown_metadata() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"old A")?;
    write(&fx.root, "other.txt", b"untouched")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    write(&fx.root, "a.txt", b"new A")?;
    let original_permissions = fs::metadata(fx.root.join("a.txt"))?.permissions();
    let mut readonly = original_permissions.clone();
    readonly.set_readonly(true);
    fs::set_permissions(fx.root.join("a.txt"), readonly)?;
    assert!(store.record(RecordOptions::default())?.created);
    let plan = store.plan_restore_selected(initial.id, &["a.txt".into()])?;
    assert!(plan.unknown_paths.iter().any(|issue| issue.path == "a.txt"));
    let result = store.execute_restore_plan(&plan.plan_token);
    fs::set_permissions(fx.root.join("a.txt"), original_permissions)?;
    assert!(matches!(result, Err(HistoryError::UnsupportedFidelity(_))));
    assert_eq!(read(&fx.root, "a.txt")?, b"new A");
    assert_eq!(read(&fx.root, "other.txt")?, b"untouched");
    assert!(store.pending_recovery()?.is_none());
    Ok(())
}

#[test]
fn p0_pinned_point_survives_branch_cleanup_reopen_and_can_still_be_restored() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, "a.txt", b"base")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    let main_id = store.active_branch()?.ok_or("missing main plan")?.id;
    write(&fx.root, "a.txt", b"main state")?;
    let main_change = store.record(RecordOptions::default())?;
    let unused_branch = store.create_branch(main_change.snapshot.id, Some("unused"), None)?;
    let first_restore = store.restore_snapshot(initial.id)?;
    let abandoned_branch = first_restore.branch.id;
    write(&fx.root, "alt-only.bin", &vec![b'z'; 32 * 1024])?;
    let abandoned = store.record(RecordOptions::default())?;
    let pinned = store.set_snapshot_pinned(abandoned.snapshot.id, true)?;
    assert!(pinned.pinned);
    let back = store.restore_snapshot(first_restore.undo_point.id)?;
    assert_eq!(back.branch.id, main_id);
    store.delete_branch(unused_branch.id)?;
    store.delete_branch(abandoned_branch)?;
    // With undo links explicitly forgotten, the pin is the only root keeping this point alive.
    let preview = store.gc_preview_with(true)?;
    assert!(
        preview.obsolete_snapshots >= 1,
        "GC should still reclaim unpinned leftovers while keeping the pinned root"
    );
    assert!(preview.cleared_undo_links >= 1);
    let report = store.garbage_collect_with(true)?;
    assert!(report.removed_snapshots >= 1);
    let kept = store
        .snapshot(abandoned.snapshot.id)?
        .ok_or("pinned point was removed by GC")?;
    assert!(kept.pinned);
    assert!(!fx.root.join("alt-only.bin").exists());
    drop(store);

    let mut reopened = fx.open()?;
    let kept = reopened
        .snapshot(abandoned.snapshot.id)?
        .ok_or("pinned point disappeared after reopen")?;
    assert!(kept.pinned);
    let restored = reopened.restore_snapshot(abandoned.snapshot.id)?;
    assert_eq!(read(&fx.root, "alt-only.bin")?, vec![b'z'; 32 * 1024]);
    assert_eq!(restored.restored_from, abandoned.snapshot.id);
    let released = reopened.set_snapshot_pinned(abandoned.snapshot.id, false)?;
    assert!(!released.pinned);
    Ok(())
}

#[test]
fn p0_git_metadata_is_never_captured_or_restored_by_file_history() -> TestResult {
    let fx = Fixture::new()?;
    write(&fx.root, ".git/HEAD", b"ref: refs/heads/main\n")?;
    write(&fx.root, ".git/config", b"initial git config")?;
    write(&fx.root, ".git/index", b"initial index bytes")?;
    write(&fx.root, "nested/.git/config", b"nested repo config")?;
    write(&fx.root, "a.txt", b"old")?;
    let mut store = fx.open()?;
    let initial = store.ensure_initial()?;
    let tree = store.tree_of(initial.id)?;
    assert!(
        tree.entries.keys().all(|path| !path
            .split('/')
            .any(|part| part.eq_ignore_ascii_case(".git"))),
        "Git metadata must not be saved into the FolioTrail DAG"
    );
    let preview = store.folder(initial.id, "")?;
    assert!(preview.entries.iter().all(|entry| entry.name != ".git"));

    write(&fx.root, ".git/config", b"changed outside FolioTrail")?;
    write(&fx.root, ".git/index", b"changed index bytes")?;
    write(&fx.root, "a.txt", b"new")?;
    let current = store.record(RecordOptions::default())?;
    assert!(current.created);
    assert_eq!(current.summary.total(), 1);
    let plan = store.plan_restore(initial.id)?;
    assert_eq!(plan.changes.len(), 1);
    assert_eq!(plan.changes[0].path, "a.txt");
    store.execute_restore_plan(&plan.plan_token)?;
    assert_eq!(read(&fx.root, "a.txt")?, b"old");
    assert_eq!(
        read(&fx.root, ".git/config")?,
        b"changed outside FolioTrail"
    );
    assert_eq!(read(&fx.root, ".git/index")?, b"changed index bytes");
    assert_eq!(read(&fx.root, ".git/HEAD")?, b"ref: refs/heads/main\n");
    assert_eq!(read(&fx.root, "nested/.git/config")?, b"nested repo config");
    Ok(())
}
