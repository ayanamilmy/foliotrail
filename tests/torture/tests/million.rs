//! Synthetic arena workload. This is deliberately separate from the real disk suite.
use core_model::{
    natural_cmp, DirectorySnapshotBuilder, EntryFlags, EntryKind, FileId, FilterSpec,
    SnapshotEntryInput, SortDirection, SortKey, SortSpec, VfsPath,
};
use std::{io::Write, time::Instant};
#[test]
#[ignore = "one million generated index rows"]
fn million() -> std::io::Result<()> {
    let start = Instant::now();
    let mut builder =
        DirectorySnapshotBuilder::with_capacity(VfsPath::from_raw("/fixture"), 1_000_000);
    for i in 0..1_000_000 {
        builder.push(SnapshotEntryInput {
            name: &format!("asset_{i:06}.txt"),
            file_id: FileId::new(1, i + 1),
            kind: EntryKind::File,
            size: i as u64,
            modified_ns: 0,
            created_ns: 0,
            flags: EntryFlags::empty(),
            cloud_status: Default::default(),
        });
    }
    let snap = builder.build();
    let build = start.elapsed();
    let mut samples = vec![];
    for k in 0..5 {
        let filter = FilterSpec {
            query: format!("asset_{k}5"),
            show_hidden: false,
        };
        let sort = SortSpec {
            key: SortKey::Size,
            direction: SortDirection::Descending,
            folders_first: true,
        };
        let start = Instant::now();
        let rows = snap.compute_view(&filter, &sort, natural_cmp);
        samples.push(start.elapsed());
        assert_eq!(rows.len(), 10_000);
    }
    if let Some(path) = std::env::var_os("FT_MILLION_REPORT") {
        let mut out = std::fs::File::create_new(path)?;
        writeln!(
            out,
            "synthetic rows 1000000 build {build:?}, filter + sort 10000 hits {samples:?}"
        )?;
    }
    Ok(())
}
