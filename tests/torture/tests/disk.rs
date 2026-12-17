use core_model::{natural_cmp, FilterSpec, SortDirection, SortKey, SortSpec, VfsPath};
use core_vfs::{LocalVfs, VfsBackend};
use std::{fs, time::Instant};
use tokio_util::sync::CancellationToken;
#[tokio::test]
#[ignore = "explicit 100k file stress, writes only inside a temporary directory"]
async fn real_disk_pressure() -> Result<(), Box<dyn std::error::Error>> {
    let root = tempfile::tempdir()?;
    let src = root.path().join("source");
    let dst = root.path().join("dest");
    fs::create_dir(&src)?;
    fs::create_dir(&dst)?;
    let mut sources = Vec::new();
    let start = Instant::now();
    for n in 0..100_000 {
        let p = src.join(format!("asset_{n:06}.txt"));
        fs::write(&p, n.to_string())?;
        if n < 50_000 {
            sources.push(VfsPath::from_raw(&p.to_string_lossy()));
        }
    }
    let created = start.elapsed();
    let start = Instant::now();
    let view = LocalVfs::new()
        .list_dir(
            &VfsPath::from_raw(&src.to_string_lossy()),
            CancellationToken::new(),
        )
        .await?;
    let listed = start.elapsed();
    assert_eq!(view.len(), 100_000);
    let filter = FilterSpec {
        query: "asset_05".into(),
        show_hidden: false,
    };
    let sort = SortSpec {
        key: SortKey::Size,
        direction: SortDirection::Descending,
        folders_first: true,
    };
    let start = Instant::now();
    let result = view.compute_view(&filter, &sort, natural_cmp);
    let filtered = start.elapsed();
    assert_eq!(result.len(), 10_000);
    let start = Instant::now();
    let records = core_ops::copy_items(
        10,
        sources,
        VfsPath::from_raw(&dst.to_string_lossy()),
        core_ops::ConflictPolicy::KeepBoth,
        CancellationToken::new(),
        |_| {},
    )
    .await?;
    let copied = start.elapsed();
    assert_eq!(records.len(), 50_000);
    assert_eq!(fs::read_dir(&dst)?.count(), 50_000);
    assert_eq!(fs::read(dst.join("asset_049999.txt"))?, b"49999");
    tracing::info!(?created, ?listed, ?filtered, ?copied, "disk pressure");
    if let Some(p) = std::env::var_os("FT_TEST_REPORT") {
        use std::io::Write;
        let mut out = fs::File::create_new(p)?;
        writeln!(out,"100k create {created:?}, list {listed:?}, filter+sort to 10k {filtered:?}, 50k copy+verify {copied:?}")?;
    }
    Ok(())
}

#[cfg(windows)]
#[tokio::test]
async fn live_junction_cycle_refused() -> Result<(), Box<dyn std::error::Error>> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("tree");
    let dst = tmp.path().join("out");
    fs::create_dir(&root)?;
    fs::create_dir(&dst)?;
    fs::write(root.join("keep"), b"safe")?;
    let junction = root.join("loop");
    let shell = std::env::var_os("SystemRoot").ok_or("missing system directory")?;
    let status=std::process::Command::new(std::path::PathBuf::from(shell).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
 .env("FT_FIXTURE",&root).env("FT_LINK",&junction)
 .args(["-NoProfile","-NonInteractive","-Command","New-Item -ItemType Junction -Path $env:FT_LINK -Target $env:FT_FIXTURE -ErrorAction Stop | Out-Null"]).status()?;
    assert!(status.success());
    let result = core_ops::copy_items(
        1,
        vec![VfsPath::from_raw(&root.to_string_lossy())],
        VfsPath::from_raw(&dst.to_string_lossy()),
        core_ops::ConflictPolicy::KeepBoth,
        CancellationToken::new(),
        |_| {},
    )
    .await;
    fs::remove_dir(&junction)?;
    assert!(result.is_err());
    assert!(!dst.join("tree").exists());
    assert_eq!(fs::read(root.join("keep"))?, b"safe");
    Ok(())
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_ten_thousand_renames() -> Result<(), Box<dyn std::error::Error>> {
    use std::{sync::Arc, time::Duration};
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let signal = Arc::new(tokio::sync::Notify::new());
    let callback = signal.clone();
    let _guard = core_watch::ActiveDirWatch::start(
        &VfsPath::from_raw(&root.to_string_lossy()),
        Duration::from_millis(75),
        &tokio::runtime::Handle::current(),
        move |batch| {
            if !batch.is_empty() {
                callback.notify_one()
            }
        },
    )?;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let a = root.join("edit.tmp");
    let b = root.join("document");
    fs::write(&a, b"verified")?;
    for _ in 0..5000 {
        fs::rename(&a, &b)?;
        fs::rename(&b, &a)?;
    }
    tokio::time::timeout(Duration::from_secs(3), signal.notified()).await?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let _ = tokio::time::timeout(Duration::from_millis(150), signal.notified()).await;
    fs::rename(&a, &b)?;
    tokio::time::timeout(Duration::from_secs(3), signal.notified()).await?;
    assert_eq!(fs::read(b)?, b"verified");
    Ok(())
}
