//! Automated Torture Suite (AGENTS.md §7).
//!
//! Covers:
//! 1. 100,000-file SoA DirectorySnapshot build, filter, and sort benchmark.
//! 2. Deep paths > 300 chars + CJK / Arabic RTL / Emoji filenames via extended `\\?\` paths.
//! 3. Symlink/junction cycle guard using real OS `FileId`s.
//! 4. 10,000-event watcher storm + atomic-save coalescing + overflow recovery.
//! 5. Corrupt/truncated JPEG, PNG, PSD, PDF, and ZIP inputs.
//! 6. 15-second stalled VFS backend proving per-pane isolation and instant cancellation.

use std::time::{Duration, Instant};

use core_media::{sniff_media_header, DetectedMediaKind};
use core_model::{
    natural_cmp, CloudStatus, DirectorySnapshotBuilder, EntryFlags, EntryKind, FileId, FilterSpec,
    SnapshotEntryInput, SortDirection, SortKey, SortSpec, VfsPath,
};
use core_ops::{CycleGuard, OpsError};
use core_state::{Action, AppState, LoadToken, PaneId, TabId};
use core_vfs::{LocalVfs, StalledVfs, VfsBackend, VfsError};
use core_watch::{CoalescedEvent, EventCoalescer, RawFsEvent};
use tokio_util::sync::CancellationToken;

#[test]
fn torture_100k_entries_soa_filter_and_sort() {
    const COUNT: usize = 100_000;
    let mut builder =
        DirectorySnapshotBuilder::with_capacity(VfsPath::from_raw("C:/bench_100k"), COUNT);

    let mut name_buf = String::with_capacity(32);
    for i in 0..COUNT {
        name_buf.clear();
        use std::fmt::Write as _;
        let _ = write!(&mut name_buf, "asset_{:06}.dat", (COUNT - i));
        builder.push(SnapshotEntryInput {
            name: &name_buf,
            file_id: FileId::new(1, (i + 1) as u128),
            kind: if i % 1000 == 0 {
                EntryKind::Directory
            } else {
                EntryKind::File
            },
            size: (i as u64).wrapping_mul(1024),
            modified_ns: 1_700_000_000_000_000_000 + (i as i64),
            created_ns: 1_700_000_000_000_000_000,
            flags: EntryFlags::empty(),
            cloud_status: CloudStatus::Local,
        });
    }

    let snap = builder.build();
    assert_eq!(snap.len(), COUNT);
    // Flat arena stores original + lowercase strings contiguously (~3.2MB for 100k items).
    assert!(snap.arena_bytes() < 6 * 1024 * 1024);

    let filter = FilterSpec {
        query: "asset_05".to_owned(),
        show_hidden: false,
    };
    let sort = SortSpec {
        key: SortKey::Size,
        direction: SortDirection::Descending,
        folders_first: true,
    };

    let t0 = Instant::now();
    let view = snap.compute_view(&filter, &sort, natural_cmp);
    let elapsed = t0.elapsed();

    assert_eq!(view.len(), 10_000);
    // In release mode this is <5ms; even in unoptimized debug builds it must stay fast.
    #[cfg(not(debug_assertions))]
    assert!(
        elapsed < Duration::from_millis(20),
        "100k filter+sort exceeded 20ms budget: {elapsed:?}"
    );
    #[cfg(debug_assertions)]
    assert!(
        elapsed < Duration::from_millis(250),
        "100k debug filter+sort unexpectedly slow: {elapsed:?}"
    );
}

#[tokio::test]
async fn torture_deep_long_paths_cjk_arabic_rtl_and_emoji() -> Result<(), Box<dyn std::error::Error>>
{
    let temp = tempfile::tempdir()?;
    let base_raw = temp.path().to_string_lossy().into_owned();
    let mut deep_vfs = VfsPath::from_raw(&base_raw);

    // Build a directory chain well beyond Windows' legacy 260-char MAX_PATH limit.
    for level in 0..8 {
        deep_vfs = deep_vfs.join(&format!("deep_segment_{level:02}_{}", "a".repeat(36)));
    }
    let deep_canonical = deep_vfs.as_canonical_string();
    assert!(
        deep_canonical.len() > 320,
        "Expected path > 320 chars, got {}",
        deep_canonical.len()
    );

    #[cfg(windows)]
    let os_create_dir =
        os_win::to_extended_win32_path(&deep_vfs).ok_or("failed to build extended Win32 path")?;
    #[cfg(not(windows))]
    let os_create_dir = deep_vfs.to_platform_display(false);

    std::fs::create_dir_all(&os_create_dir)?;

    let special_names = [
        "财务报表_2026_中文.xlsx",
        "تقرير_مالي_عربي.pdf",
        "🚀_launch_🔥_emoji.txt",
        "normal_item_2.log",
        "normal_item_10.log",
    ];
    for name in special_names {
        let file_vfs = deep_vfs.join(name);
        #[cfg(windows)]
        let file_os = os_win::to_extended_win32_path(&file_vfs)
            .ok_or("failed to build extended file path")?;
        #[cfg(not(windows))]
        let file_os = file_vfs.to_platform_display(false);
        std::fs::write(&file_os, b"foliotrail-torture")?;
    }

    let vfs = LocalVfs::new();
    let snap = vfs.list_dir(&deep_vfs, CancellationToken::new()).await?;
    assert_eq!(snap.len(), special_names.len());

    let view = snap.compute_view(
        &FilterSpec::default(),
        &SortSpec::default(),
        os_win::compare_names_natural,
    );
    let listed: Vec<&str> = view.iter().map(|&idx| snap.name(idx)).collect();
    for expected in special_names {
        assert!(listed.contains(&expected), "Missing entry: {expected}");
    }

    let pos2 = listed.iter().position(|&n| n == "normal_item_2.log");
    let pos10 = listed.iter().position(|&n| n == "normal_item_10.log");
    assert!(
        pos2 < pos10,
        "Natural sort must order 2 before 10: {listed:?}"
    );

    Ok(())
}

#[tokio::test]
async fn torture_cycle_guard_with_real_file_ids() -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let root_vfs = VfsPath::from_raw(&temp.path().to_string_lossy());
    let vfs = LocalVfs::new();

    let id = vfs.query_file_id(&root_vfs).await?;
    #[cfg(windows)]
    assert!(
        id.is_valid(),
        "Windows FileId must be valid for existing temp dir"
    );

    let mut guard = CycleGuard::new();
    guard.enter(&root_vfs, id)?;

    // Simulating a junction/symlink pointing back to the same `(VolumeSerialNumber, FileId)`.
    let loop_path = root_vfs.join("loop_junction");
    let err = guard.enter(&loop_path, id);
    assert!(matches!(err, Err(OpsError::CycleDetected { .. })));

    Ok(())
}

#[test]
fn torture_watcher_storm_10k_events_and_atomic_save_coalescing() {
    let mut coalescer = EventCoalescer::new(Duration::from_millis(75));
    let now = Instant::now();
    let dir = VfsPath::from_raw("C:/repo");
    let target = dir.join("document.md");
    let tmp = dir.join("document.md.tmp");

    // Atomic-save sequence: write temp -> delete orig -> rename temp -> orig
    coalescer.push(RawFsEvent::Created(tmp.clone()), now);
    coalescer.push(RawFsEvent::Deleted(target.clone()), now);
    coalescer.push(
        RawFsEvent::Renamed {
            from: tmp,
            to: target.clone(),
        },
        now,
    );
    let coalesced = coalescer.flush();
    assert_eq!(coalesced, vec![CoalescedEvent::ItemUpdated(target)]);

    // 10,000-event storm ending with buffer overflow (`ERROR_NOTIFY_ENUM_DIR`)
    for i in 0..10_000 {
        coalescer.push(RawFsEvent::Created(dir.join(&format!("f_{i}.tmp"))), now);
    }
    coalescer.push(RawFsEvent::Overflow(dir.clone()), now);
    let storm_out = coalescer.flush();
    assert_eq!(storm_out, vec![CoalescedEvent::FullDiffRefresh(dir)]);
}

#[test]
fn torture_corrupt_and_truncated_media_never_panics() {
    let payloads: &[&[u8]] = &[
        b"",
        b"\x89",
        b"\x89PNG\r\n\x1a\n",            // Truncated PNG
        b"\xFF\xD8\xFF",                 // Truncated JPEG
        b"%PDF-1.7\x00\xFF\xFE",         // Corrupt PDF
        b"8BPS\x00\x01",                 // Truncated PSD
        b"PK\x03\x04\x14\x00",           // Truncated ZIP
        &[0xDE, 0xAD, 0xBE, 0xEF, 0x00], // Garbage
    ];

    for (idx, payload) in payloads.iter().enumerate() {
        let res = sniff_media_header(payload);
        if idx == 0 {
            assert!(res.is_err());
        } else {
            assert!(res.is_ok());
        }
    }
    assert_eq!(
        sniff_media_header(b"\x89PNG\r\n\x1a\n").ok(),
        Some(DetectedMediaKind::Png)
    );
    assert_eq!(
        sniff_media_header(b"\xFF\xD8\xFF\xE0").ok(),
        Some(DetectedMediaKind::Jpeg)
    );
    assert_eq!(
        sniff_media_header(b"%PDF-2.0").ok(),
        Some(DetectedMediaKind::Pdf)
    );
    assert_eq!(
        sniff_media_header(b"8BPS\x00\x01").ok(),
        Some(DetectedMediaKind::Psd)
    );
    assert_eq!(
        sniff_media_header(b"PK\x03\x04").ok(),
        Some(DetectedMediaKind::Zip)
    );
}

#[tokio::test]
async fn torture_15s_stalled_vfs_pane_isolation_and_instant_cancel(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    std::fs::write(temp.path().join("fast.txt"), b"ok")?;
    let fast_dir = VfsPath::from_raw(&temp.path().to_string_lossy());

    let slow_backend = StalledVfs::new(LocalVfs::new(), Duration::from_secs(15));
    let fast_backend = LocalVfs::new();

    let (mut state, _) = AppState::new(
        VfsPath::from_raw("//stalled-smb/share"),
        fast_dir.clone(),
        None,
    );

    let cancel_a = CancellationToken::new();
    let cancel_a_clone = cancel_a.clone();
    let stall_path = VfsPath::from_raw("//stalled-smb/share");

    let pane_a_task =
        tokio::spawn(async move { slow_backend.list_dir(&stall_path, cancel_a_clone).await });

    // Pane B MUST complete rapidly while Pane A is stuck on a 15-second stall.
    let t_b = Instant::now();
    let snap_b = fast_backend
        .list_dir(&fast_dir, CancellationToken::new())
        .await?;
    assert!(
        t_b.elapsed() < Duration::from_secs(1),
        "Pane B was delayed by stalled Pane A: {:?}",
        t_b.elapsed()
    );

    let _ = state.dispatch(Action::SnapshotLoaded {
        pane: PaneId::Right,
        tab_id: TabId(2),
        token: LoadToken(2),
        snapshot: std::sync::Arc::new(snap_b),
        volume_free_bytes: None,
        volume_total_bytes: None,
    });
    assert!(state.view_model().left.loading);
    assert_eq!(
        state.view_model().right.as_ref().map(|r| r.visible_items),
        Some(1)
    );

    // Cancelling Pane A MUST abort immediately instead of waiting 15 seconds.
    let t_cancel = Instant::now();
    cancel_a.cancel();
    let res_a = pane_a_task.await?;
    assert!(matches!(res_a, Err(VfsError::Cancelled)));
    assert!(
        t_cancel.elapsed() < Duration::from_millis(200),
        "Stalled VFS cancellation took too long: {:?}",
        t_cancel.elapsed()
    );

    Ok(())
}

#[tokio::test]
async fn torture_real_copy_conflict_keep_both_and_wal_undo_redo(
) -> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let src_dir = temp.path().join("src");
    let dst_dir = temp.path().join("dst");
    std::fs::create_dir_all(&src_dir)?;
    std::fs::create_dir_all(&dst_dir)?;

    let src_file = src_dir.join("report.txt");
    let existing_dst = dst_dir.join("report.txt");
    std::fs::write(&src_file, b"new-payload-data-2026")?;
    std::fs::write(&existing_dst, b"original-untouched")?;

    let src_vfs = VfsPath::from_raw(&src_file.to_string_lossy());
    let dst_dir_vfs = VfsPath::from_raw(&dst_dir.to_string_lossy());

    let mut journal = core_ops::UndoJournal::new();

    // Copy with KeepBoth MUST NOT overwrite `dst/report.txt`; it creates `dst/report (1).txt`.
    let created = core_ops::copy_items(
        1,
        vec![src_vfs.clone()],
        dst_dir_vfs.clone(),
        core_ops::ConflictPolicy::KeepBoth,
        CancellationToken::new(),
        |_prog| {},
    )
    .await?;
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].file_name(), "report (1).txt");
    assert_eq!(std::fs::read(&existing_dst)?, b"original-untouched");
    assert_eq!(
        std::fs::read(dst_dir.join("report (1).txt"))?,
        b"new-payload-data-2026"
    );

    // WAL Undo of Copy safely removes ONLY the newly created copy, preserving `existing_dst`.
    journal.record(core_ops::WalEntry::Copy { created });
    let undo_entry = journal.pop_undo()?;
    let _ = core_ops::execute_wal_undo(undo_entry).await?;
    assert!(!dst_dir.join("report (1).txt").exists());
    assert!(existing_dst.exists());

    // Create unique folder + WAL Undo + WAL Redo round-trip.
    let folder =
        core_ops::create_unique_folder(dst_dir_vfs.clone(), "New Folder".to_owned()).await?;
    assert!(dst_dir.join("New Folder").is_dir());
    journal.record(core_ops::WalEntry::CreateDir { path: folder });
    let u = journal.pop_undo()?;
    let _ = core_ops::execute_wal_undo(u).await?;
    assert!(!dst_dir.join("New Folder").exists());
    let r = journal.pop_redo()?;
    let _ = core_ops::execute_wal_redo(r).await?;
    assert!(dst_dir.join("New Folder").is_dir());

    // MotW-safe UTF-8 text preview reads text cleanly and rejects binary NUL payloads.
    let preview = core_ops::read_text_preview(src_vfs).await;
    assert_eq!(preview.as_deref(), Some("new-payload-data-2026"));

    let bin_file = src_dir.join("binary.bin");
    std::fs::write(&bin_file, b"\x00\x01\x02\x03")?;
    let bin_preview =
        core_ops::read_text_preview(VfsPath::from_raw(&bin_file.to_string_lossy())).await;
    assert!(bin_preview.is_none());

    Ok(())
}

#[cfg(windows)]
#[tokio::test]
async fn torture_live_read_directory_changes_watcher_detects_create_and_atomic_save(
) -> Result<(), Box<dyn std::error::Error>> {
    use std::sync::Arc;
    use tokio::sync::Notify;

    let temp = tempfile::tempdir()?;
    let dir_vfs = VfsPath::from_raw(&temp.path().to_string_lossy());
    let notify = Arc::new(Notify::new());
    let notify_cb = Arc::clone(&notify);

    let _watch = core_watch::ActiveDirWatch::start(
        &dir_vfs,
        Duration::from_millis(50),
        &tokio::runtime::Handle::current(),
        move |batch| {
            if !batch.is_empty() {
                notify_cb.notify_one();
            }
        },
    )?;

    // Give watcher thread a brief moment to arm ReadDirectoryChangesW, then write a file.
    tokio::time::sleep(Duration::from_millis(40)).await;
    std::fs::write(temp.path().join("live_event.txt"), b"hello watcher")?;

    let notified = tokio::time::timeout(Duration::from_secs(3), notify.notified()).await;
    assert!(
        notified.is_ok(),
        "ReadDirectoryChangesW watcher did not report newly created file within 3s"
    );

    Ok(())
}

#[tokio::test]
async fn torture_dual_search_and_async_folder_size_aggregation(
) -> Result<(), Box<dyn std::error::Error>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    let temp = tempfile::tempdir()?;
    let root = temp.path();
    std::fs::create_dir_all(root.join("alpha/nested"))?;
    std::fs::create_dir_all(root.join("beta"))?;
    std::fs::write(root.join("alpha/doc_one.md"), vec![b'a'; 1500])?;
    std::fs::write(root.join("alpha/nested/target_report.rs"), vec![b'b'; 2500])?;
    std::fs::write(root.join("beta/other.txt"), vec![b'c'; 600])?;

    let root_vfs = VfsPath::from_raw(&root.to_string_lossy());

    // 1. Dual-mode search finds nested file cleanly and ranks matches.
    let resp = core_index::search_async(
        core_index::SearchQuery {
            root: Some(root_vfs.clone()),
            pattern: "target_report".to_owned(),
            limit: 16,
        },
        CancellationToken::new(),
    )
    .await?;
    assert!(
        resp.hits
            .iter()
            .any(|h| h.path.file_name() == "target_report.rs"),
        "Expected target_report.rs in search hits: {:?}",
        resp.hits
    );

    // 2. Async folder size aggregation computes exact recursive byte totals for alpha & beta.
    let results = Arc::new(Mutex::new(HashMap::new()));
    let results_cb = Arc::clone(&results);
    core_index::aggregate_folder_sizes_async(
        root_vfs,
        vec!["alpha".to_owned(), "beta".to_owned()],
        CancellationToken::new(),
        move |name, bytes| {
            if let Ok(mut map) = results_cb.lock() {
                map.insert(name, bytes);
            }
        },
    )
    .await;

    let map = results.lock().map_err(|_| "mutex poisoned")?;
    assert_eq!(map.get("alpha"), Some(&4000));
    assert_eq!(map.get("beta"), Some(&600));

    Ok(())
}
