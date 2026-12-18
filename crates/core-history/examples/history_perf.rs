//! Isolated baseline for File History first snapshot / unchanged sync / incremental record /
//! restore planning and apply. Uses only tempfile directories; never a personal folder.
//!
//! Usage: cargo run --release -p core-history --example history_perf -- out.json 1000 3
#![allow(clippy::print_stdout)]

use std::error::Error;
use std::fs;
use std::path::Path;
use std::time::Instant;

use core_history::{HistoryStore, RecordOptions};
use serde_json::{json, Value};

fn elapsed_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn write_fixture(root: &Path, files: usize) -> Result<(), Box<dyn Error>> {
    fs::create_dir_all(root)?;
    for index in 0..files {
        let directory = root.join(format!("folder-{:03}", index % 100));
        if index < 100 {
            fs::create_dir_all(&directory)?;
        }
        fs::write(
            directory.join(format!("item-{index:06}.txt")),
            format!("fixture {index}\n"),
        )?;
    }
    Ok(())
}

fn fixture_files(root: &Path) -> Result<Vec<std::path::PathBuf>, Box<dyn Error>> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(directory) = stack.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                stack.push(entry.path());
            } else {
                out.push(entry.path());
            }
        }
    }
    Ok(out)
}

fn median(samples: &[Value], key: &str) -> Option<f64> {
    let mut values: Vec<f64> = samples
        .iter()
        .filter_map(|sample| sample.get(key).and_then(Value::as_f64))
        .collect();
    values.sort_by(f64::total_cmp);
    if values.is_empty() {
        None
    } else {
        Some(values[values.len() / 2])
    }
}

fn run(files: usize, iterations: usize) -> Result<Value, Box<dyn Error>> {
    let mut samples = Vec::new();
    for _ in 0..iterations {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("watched");
        let data = temp.path().join("history");
        write_fixture(&root, files)?;
        let fixture = fixture_files(&root)?;
        let start = Instant::now();
        let mut raw_bytes = 0usize;
        for path in &fixture {
            raw_bytes = raw_bytes.saturating_add(fs::read(path)?.len());
        }
        let raw_read_ms = elapsed_ms(start);
        let start = Instant::now();
        for path in &fixture {
            let _ = fs::metadata(path)?;
        }
        let raw_metadata_ms = elapsed_ms(start);
        #[cfg(windows)]
        let raw_identity_ms = {
            let start = Instant::now();
            for path in &fixture {
                let _ = os_win::query_path_file_identity_sync(path);
            }
            elapsed_ms(start)
        };
        #[cfg(not(windows))]
        let raw_identity_ms = 0.0;

        let start = Instant::now();
        let mut store = HistoryStore::open(&root, &data)?;
        let open_ms = elapsed_ms(start);

        let start = Instant::now();
        let initial = store.ensure_initial()?;
        let first_snapshot_ms = elapsed_ms(start);

        let start = Instant::now();
        let unchanged = store.record(RecordOptions::default())?;
        let unchanged_sync_ms = elapsed_ms(start);
        if unchanged.created {
            return Err("unchanged fixture unexpectedly created a snapshot".into());
        }
        let start = Instant::now();
        let warm_unchanged = store.record(RecordOptions::default())?;
        let warm_unchanged_sync_ms = elapsed_ms(start);
        if warm_unchanged.created {
            return Err("second unchanged sync unexpectedly created a snapshot".into());
        }

        let changed_path = root.join("folder-000").join("item-000000.txt");
        fs::write(&changed_path, "changed fixture content\n")?;
        let start = Instant::now();
        let changed = store.record(RecordOptions::default())?;
        let incremental_record_ms = elapsed_ms(start);
        if !changed.created {
            return Err("changed fixture did not create a snapshot".into());
        }

        let start = Instant::now();
        let plan = store.plan_restore(initial.id)?;
        let plan_restore_ms = elapsed_ms(start);
        let start = Instant::now();
        let outcome = store.execute_restore_plan(&plan.plan_token)?;
        let restore_apply_ms = elapsed_ms(start);
        if outcome.snapshot.tree.is_empty() {
            return Err("restore produced no snapshot".into());
        }
        let stats = store.storage_stats()?;
        samples.push(json!({
            "files": files,
            "open_ms": open_ms,
            "first_snapshot_ms": first_snapshot_ms,
            "unchanged_sync_ms": unchanged_sync_ms,
            "warm_unchanged_sync_ms": warm_unchanged_sync_ms,
            "incremental_record_ms": incremental_record_ms,
            "plan_restore_ms": plan_restore_ms,
            "restore_apply_ms": restore_apply_ms,
            "raw_read_ms": raw_read_ms,
            "raw_metadata_ms": raw_metadata_ms,
            "raw_identity_ms": raw_identity_ms,
            "raw_bytes": raw_bytes,
            "history_disk_bytes_after_restore": stats.total_disk_bytes,
        }));
    }
    let mut summary = serde_json::Map::new();
    for key in [
        "open_ms",
        "first_snapshot_ms",
        "unchanged_sync_ms",
        "incremental_record_ms",
        "plan_restore_ms",
        "restore_apply_ms",
    ] {
        if let Some(value) = median(&samples, key) {
            summary.insert(format!("median_{key}"), json!(value));
        }
    }
    Ok(json!({
        "files": files,
        "iterations": iterations,
        "platform": std::env::consts::OS,
        "sync_implementation": "full_sha256_scan_no_stat_cache",
        "samples": samples,
        "summary": summary,
    }))
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    let out = args
        .get(1)
        .map(String::as_str)
        .unwrap_or("history-perf.json");
    let files: usize = args.get(2).map(String::as_str).unwrap_or("100").parse()?;
    let iterations: usize = args.get(3).map(String::as_str).unwrap_or("3").parse()?;
    let report = run(files, iterations.max(1))?;
    fs::write(out, serde_json::to_string_pretty(&report)?)?;
    println!("{report}");
    Ok(())
}
