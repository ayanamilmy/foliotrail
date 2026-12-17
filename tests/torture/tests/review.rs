use core_model::VfsPath;
#[tokio::test]
async fn preserve_later_files() -> Result<(), Box<dyn std::error::Error>> {
    let d = tempfile::tempdir()?;
    let p = VfsPath::from_raw(&d.path().to_string_lossy());
    let path = core_ops::create_unique_folder(p, "fresh".to_owned()).await?;
    let added = d.path().join("fresh").join("added.txt");
    std::fs::write(&added, b"added after creation")?;
    let result = core_ops::execute_wal_undo(core_ops::WalEntry::CreateDir { path }).await;
    assert!(added.exists(), "added file lost, undo result {result:?}");
    Ok(())
}
#[tokio::test]
async fn preserve_edits() -> Result<(), Box<dyn std::error::Error>> {
    let d = tempfile::tempdir()?;
    let f = d.path().join("note.txt");
    std::fs::write(&f, b"original")?;
    let dst = d.path().join("dst");
    std::fs::create_dir(&dst)?;
    let created = core_ops::copy_items(
        1,
        vec![VfsPath::from_raw(&f.to_string_lossy())],
        VfsPath::from_raw(&dst.to_string_lossy()),
        core_ops::ConflictPolicy::KeepBoth,
        tokio_util::sync::CancellationToken::new(),
        |_| {},
    )
    .await?;
    let out = dst.join("note.txt");
    std::fs::write(&out, b"edited")?;
    let result = core_ops::execute_wal_undo(core_ops::WalEntry::Copy { created }).await;
    assert!(out.exists(), "edited file lost, undo result {result:?}");
    Ok(())
}

use core_ops::{execute_wal_redo, execute_wal_undo, UndoJournal, WalEntry};
use std::{fs, path::Path};
type TestResult = Result<(), Box<dyn std::error::Error>>;
fn path(p: &Path) -> VfsPath {
    VfsPath::from_raw(&p.to_string_lossy())
}

async fn copied(src: &[&Path], dst: &Path) -> Result<UndoJournal, core_ops::OpsError> {
    let created = core_ops::copy_items(
        42,
        src.iter().map(|p| path(p)).collect(),
        path(dst),
        core_ops::ConflictPolicy::KeepBoth,
        tokio_util::sync::CancellationToken::new(),
        |_| {},
    )
    .await?;
    let mut journal = UndoJournal::new();
    journal.record(WalEntry::Copy { created });
    Ok(journal)
}

#[tokio::test]
async fn batch_validates_every_item_and_redoes_without_source() -> TestResult {
    let temp = tempfile::tempdir()?;
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    let dir = temp.path().join("out");
    fs::create_dir(&dir)?;
    fs::write(&a, b"old")?;
    fs::write(&b, b"two")?;
    let mut journal = copied(&[&a, &b], &dir).await?;
    let first = dir.join("a");
    let second = dir.join("b");
    let mtime = first.metadata()?.modified()?;
    fs::write(&first, b"NEW")?;
    fs::File::options()
        .write(true)
        .open(&first)?
        .set_modified(mtime)?;
    assert!(execute_wal_undo(journal.pop_undo()?).await.is_err());
    assert_eq!(fs::read(&first)?, b"NEW");
    assert_eq!(fs::read(&second)?, b"two");
    assert!(journal.can_undo() && !journal.can_redo());
    fs::write(&first, b"old")?;
    fs::File::options()
        .write(true)
        .open(&first)?
        .set_modified(mtime)?;
    let ticket = journal.pop_undo()?;
    assert!(journal.pop_undo().is_err());
    drop(ticket);
    execute_wal_undo(journal.pop_undo()?).await?;
    assert!(!first.exists() && !second.exists());
    fs::write(&first, b"reused")?;
    assert!(execute_wal_redo(journal.pop_redo()?).await.is_err());
    assert!(journal.can_redo() && !journal.can_undo());
    assert_eq!(fs::read(&first)?, b"reused");
    fs::rename(&first, temp.path().join("foreign"))?;
    fs::write(&a, b"changed source")?;
    execute_wal_redo(journal.pop_redo()?).await?;
    assert_eq!(fs::read(first)?, b"old");
    assert_eq!(fs::read(second)?, b"two");
    Ok(())
}

#[tokio::test]
async fn folder_replacement_and_tree_changes_are_not_owned() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let receipt = core_ops::create_unique_folder(path(root), "box".into()).await?;
    let dir = root.join("box");
    fs::rename(&dir, root.join("saved"))?;
    fs::create_dir(&dir)?;
    assert!(execute_wal_undo(WalEntry::CreateDir { path: receipt })
        .await
        .is_err());
    assert!(dir.is_dir());
    let src = root.join("project");
    fs::create_dir(&src)?;
    fs::write(src.join("a"), b"same")?;
    let mut j = copied(&[&src], &dir).await?;
    let copy = dir.join("project");
    fs::write(copy.join("new"), b"mine")?;
    assert!(execute_wal_undo(j.pop_undo()?).await.is_err());
    assert_eq!(fs::read(copy.join("new"))?, b"mine");
    fs::rename(copy.join("new"), root.join("new"))?;
    fs::rename(copy.join("a"), root.join("old"))?;
    fs::hard_link(src.join("a"), copy.join("a"))?;
    assert!(execute_wal_undo(j.pop_undo()?).await.is_err());
    assert_eq!(fs::read(src.join("a"))?, b"same");
    Ok(())
}

#[tokio::test]
async fn symlink_swap_is_refused() -> TestResult {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let src = root.join("a");
    fs::write(&src, b"safe")?;
    let dst = root.join("dst");
    fs::create_dir(&dst)?;
    let mut j = copied(&[&src], &dst).await?;
    let target = dst.join("a");
    fs::rename(&target, root.join("prior"))?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(&src, &target)?;
    #[cfg(windows)]
    if std::os::windows::fs::symlink_file(&src, &target).is_err() {
        fs::hard_link(&src, &target)?;
    }
    assert!(execute_wal_undo(j.pop_undo()?).await.is_err());
    assert_eq!(fs::read(target)?, b"safe");
    Ok(())
}

#[tokio::test]
async fn durable_copy_replay_and_process_interruption() -> TestResult {
    const VAR: &str = "FT_TEST_RESERVE_AND_EXIT";
    if let Some(path) = std::env::var_os(VAR) {
        let mut j = UndoJournal::open(Path::new(&path))?;
        let _ticket = j.pop_undo()?;
        std::process::exit(77);
    }
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let log = root.join("undo.redb");
    let dir = root.join("dest");
    fs::create_dir(&dir)?;
    let src = root.join("proof");
    fs::write(&src, b"proof")?;
    let created = core_ops::copy_items(
        1,
        vec![path(&src)],
        path(&dir),
        core_ops::ConflictPolicy::KeepBoth,
        tokio_util::sync::CancellationToken::new(),
        |_| {},
    )
    .await?;
    UndoJournal::open(&log)?.try_record(WalEntry::Copy { created })?;
    execute_wal_undo(UndoJournal::open(&log)?.pop_undo()?).await?;
    assert!(!dir.join("proof").exists());
    let rows = UndoJournal::open(&log)?.recent()?;
    assert!(rows
        .first()
        .is_some_and(|s| s.contains("Undone") && s.contains("proof →") && s.contains("ago")));
    execute_wal_redo(UndoJournal::open(&log)?.pop_redo()?).await?;
    assert_eq!(fs::read(dir.join("proof"))?, b"proof");
    let status = std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", "durable_copy_replay_and_process_interruption"])
        .env(VAR, &log)
        .status()?;
    assert_eq!(status.code(), Some(77));
    let recovered = UndoJournal::open(&log)?;
    assert!(!recovered.can_undo() && !recovered.can_redo());
    assert_eq!(fs::read(dir.join("proof"))?, b"proof");
    Ok(())
}
#[tokio::test]
async fn publish_only_after_verification() -> Result<(), Box<dyn std::error::Error>> {
    use std::{fs, io::Write};
    let d = tempfile::tempdir()?;
    let src = d.path().join("source.txt");
    let dst = d.path().join("dst");
    fs::create_dir(&dst)?;
    fs::write(&src, b"data")?;
    let other = dst.join("source.txt");
    let result = core_ops::copy_items(
        1,
        vec![VfsPath::from_raw(&src.to_string_lossy())],
        VfsPath::from_raw(&dst.to_string_lossy()),
        core_ops::ConflictPolicy::KeepBoth,
        tokio_util::sync::CancellationToken::new(),
        move |p| {
            if !p.finished {
                if let Ok(mut f) = fs::File::create_new(&other) {
                    let _ = f.write_all(b"other");
                }
            }
        },
    )
    .await;
    assert!(result.is_err(), "published before verification");
    assert_eq!(fs::read(dst.join("source.txt"))?, b"other");
    assert_eq!(fs::read(src)?, b"data");
    Ok(())
}
#[tokio::test]
async fn failed_journal_capture_must_not_undo_an_older_action(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let root = VfsPath::from_raw(&temp.path().to_string_lossy());
    let path = core_ops::create_unique_folder(root.clone(), "previous".into()).await?;
    let mut journal = core_ops::UndoJournal::new();
    journal.try_record(core_ops::WalEntry::CreateDir { path })?;
    assert!(journal
        .try_record(core_ops::WalEntry::Rename {
            from: root.join("missing"),
            to: root.join("gone")
        })
        .is_err());
    assert!(journal.pop_undo().is_err());
    Ok(())
}
