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
