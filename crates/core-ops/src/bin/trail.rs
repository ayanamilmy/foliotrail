#![forbid(unsafe_code)]
use core_ops::{
    consolidate::{self, CompareCategory, CompareReport, Inventory, Plan},
    UndoJournal,
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, IsTerminal, Write},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "Usage:
  trail compare [--summary|--json] SOURCE TARGET
  trail index OUT ROOT
  trail refresh OUT OLD ROOT
  trail find TERM INDEX...
  trail audit OLD BACKUP
  trail plan OUT NEW_DIR SOURCE...
  trail apply PLAN SHA256 [CHECKPOINT]
  trail verify PLAN";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CompareFormat {
    Auto,
    Summary,
    Json,
}

fn save(path: &str, value: &impl serde::Serialize) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    let mut file = File::create_new(path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    writeln!(io::stdout(), "sha256 {:x}", Sha256::digest(&bytes))?;
    Ok(())
}

fn load<T: serde::de::DeserializeOwned>(path: &str) -> Result<T> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn parse_compare_args(
    rest: &[String],
) -> std::result::Result<(CompareFormat, &str, &str), &'static str> {
    let mut format = CompareFormat::Auto;
    let mut paths: Vec<&str> = Vec::with_capacity(2);
    for arg in rest {
        match arg.as_str() {
            "--json" | "--format=json" => format = CompareFormat::Json,
            "--summary" | "--format=summary" => format = CompareFormat::Summary,
            flag if flag.starts_with('-') => {
                return Err("compare accepts [--summary|--json] SOURCE TARGET");
            }
            path => paths.push(path),
        }
    }
    match paths.as_slice() {
        [source, target] => Ok((format, source, target)),
        _ => Err("compare accepts [--summary|--json] SOURCE TARGET"),
    }
}

fn format_commas(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (digits.len() - idx) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn write_sample_section(
    out: &mut impl Write,
    title: &str,
    marker: &str,
    items: &[String],
    limit: usize,
) -> io::Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    writeln!(out)?;
    writeln!(out, "{title} ({}):", format_commas(items.len()))?;
    for item in items.iter().take(limit) {
        writeln!(out, "  {marker} {item}")?;
    }
    if items.len() > limit {
        writeln!(out, "  ... and {} more", format_commas(items.len() - limit))?;
    }
    Ok(())
}

fn write_compare_summary(
    out: &mut impl Write,
    report: &CompareReport,
    sample_limit: usize,
) -> io::Result<()> {
    let c = &report.counts;
    write!(
        out,
        "{} files checked  ✓ {} identical  ↪ {} relocated  ! {} modified  ✗ {} missing",
        format_commas(c.total),
        format_commas(c.same),
        format_commas(c.relocated),
        format_commas(c.different),
        format_commas(c.missing),
    )?;
    if c.unknown > 0 {
        write!(out, "  ? {} unknown", format_commas(c.unknown))?;
    }
    writeln!(out)?;
    writeln!(out, "Source: {}", report.source_root)?;
    writeln!(out, "Target: {}", report.target_root)?;

    let mut modified = Vec::new();
    let mut missing = Vec::new();
    let mut relocated = Vec::new();
    let mut unknown = Vec::new();

    for entry in &report.entries {
        match entry.category {
            CompareCategory::SamePath => {}
            CompareCategory::Different => modified.push(entry.path.clone()),
            CompareCategory::Missing => missing.push(entry.path.clone()),
            CompareCategory::Relocated => {
                let target = entry.target.as_deref().unwrap_or("?");
                relocated.push(format!("{} -> {target}", entry.path));
            }
            CompareCategory::Unknown => unknown.push(entry.path.clone()),
        }
    }

    write_sample_section(out, "Modified", "!", &modified, sample_limit)?;
    write_sample_section(out, "Missing", "✗", &missing, sample_limit)?;
    write_sample_section(out, "Relocated", "↪", &relocated, sample_limit)?;
    write_sample_section(out, "Unknown", "?", &unknown, sample_limit)?;

    if !report.shared_targets.is_empty() {
        writeln!(out)?;
        writeln!(
            out,
            "Note: {} target path(s) matched multiple source files (not independent copies).",
            format_commas(report.shared_targets.len())
        )?;
    }
    writeln!(out)?;
    writeln!(
        out,
        "Tip: run with --json for full machine-readable output."
    )
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let Some((cmd, rest)) = args.split_first() else {
        writeln!(io::stderr(), "{USAGE}")?;
        return Err("missing subcommand".into());
    };
    if matches!(cmd.as_str(), "-h" | "--help" | "help") {
        writeln!(io::stdout(), "{USAGE}")?;
        return Ok(());
    }
    match (cmd.as_str(), rest) {
        ("index", [output, root]) => save(output, &consolidate::index(root)?)?,
        ("refresh", [output, old, root]) => {
            let next = load::<Inventory>(old)?.refresh_at(root)?;
            writeln!(
                io::stdout(),
                "{} NTFS change numbers",
                next.change_numbers()
            )?;
            save(output, &next)?;
        }
        ("find", [term, files @ ..]) if !files.is_empty() => {
            let q = term.to_lowercase();
            for f in files {
                let inv: Inventory = load(f)?;
                for name in inv.names().filter(|n| n.to_lowercase().contains(&q)) {
                    writeln!(io::stdout(), "{}{}", inv.root, name)?;
                }
            }
        }
        ("audit", [a, b]) => {
            let report = load::<Inventory>(a)?.audit(&load(b)?)?;
            serde_json::to_writer_pretty(io::stdout(), &report)?;
            if report.values().any(|s| !s.starts_with("verified:")) {
                return Err("unverified items".into());
            }
        }
        ("compare", rest) => {
            let (format, source, target) = parse_compare_args(rest)?;
            let report = consolidate::compare(source, target)?;
            let use_summary = match format {
                CompareFormat::Summary => true,
                CompareFormat::Json => false,
                CompareFormat::Auto => io::stdout().is_terminal(),
            };
            let mut stdout = io::stdout().lock();
            if use_summary {
                write_compare_summary(&mut stdout, &report, 5)?;
            } else {
                serde_json::to_writer_pretty(&mut stdout, &report)?;
                writeln!(&mut stdout)?;
            }
        }
        ("plan", [file, target, roots @ ..]) => {
            let plan = consolidate::plan(target, roots)?;
            let free = plan.available().await?;
            writeln!(
                io::stdout(),
                "{} entries, {} bytes, {} free, conflicts {:?}",
                plan.outputs.len(),
                plan.bytes,
                free,
                plan.conflicts
            )?;
            save(file, &plan)?;
        }
        ("apply", [file, hash, prior @ ..]) if prior.len() <= 1 => {
            let bytes = fs::read(file)?;
            if format!("{:x}", Sha256::digest(&bytes)) != *hash {
                return Err("review plan and confirm its SHA-256".into());
            }
            let plan: Plan = serde_json::from_slice(&bytes)?;
            let mut last = 0;
            let reused = UndoJournal::local()
                .merge(&plan, prior.first().map(String::as_str), |stage, n| {
                    if n == 0 || n - last >= 16 * 1024 * 1024 {
                        writeln!(io::stderr(), "checkpoint {stage} {n}/{}", plan.bytes)?;
                        last = n;
                    }
                    Ok(())
                })
                .await?;

            writeln!(io::stdout(), "verified, {reused} prefix bytes reused")?;
        }
        ("verify", [file]) => {
            load::<Plan>(file)?.verify()?;
            writeln!(io::stdout(), "verified")?;
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_ops::consolidate::{CompareCounts, CompareEntry, SharedTarget};

    #[test]
    fn formats_numbers_with_commas() {
        assert_eq!(format_commas(0), "0");
        assert_eq!(format_commas(999), "999");
        assert_eq!(format_commas(1000), "1,000");
        assert_eq!(format_commas(1_234_567), "1,234,567");
    }

    #[test]
    fn parses_compare_flags_in_any_order() {
        let args = |xs: &[&str]| xs.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            parse_compare_args(&args(&["a", "b"])),
            Ok((CompareFormat::Auto, "a", "b"))
        );
        assert_eq!(
            parse_compare_args(&args(&["--summary", "a", "b"])),
            Ok((CompareFormat::Summary, "a", "b"))
        );
        assert_eq!(
            parse_compare_args(&args(&["a", "b", "--json"])),
            Ok((CompareFormat::Json, "a", "b"))
        );
        assert!(parse_compare_args(&args(&["--bogus", "a", "b"])).is_err());
        assert!(parse_compare_args(&args(&["only_one"])).is_err());
    }

    #[test]
    fn renders_human_readable_summary_with_samples_and_truncation() {
        let entry = |path: &str, category: CompareCategory, target: Option<&str>| CompareEntry {
            path: path.to_owned(),
            category,
            target: target.map(str::to_owned),
            other_matches: Vec::new(),
            other_match_count: 0,
            unknown: None,
            same_identity: false,
        };
        let report = CompareReport {
            source_root: "/tmp/old".to_owned(),
            target_root: "/tmp/backup".to_owned(),
            entries: vec![
                entry("/a.txt", CompareCategory::SamePath, Some("/a.txt")),
                entry(
                    "/moved-1.txt",
                    CompareCategory::Relocated,
                    Some("/sub/new-1.txt"),
                ),
                entry(
                    "/moved-2.txt",
                    CompareCategory::Relocated,
                    Some("/sub/new-2.txt"),
                ),
                entry("/diff.txt", CompareCategory::Different, Some("/diff.txt")),
                entry("/gone.txt", CompareCategory::Missing, None),
            ],
            counts: CompareCounts {
                total: 1000,
                same: 600,
                relocated: 380,
                different: 10,
                missing: 10,
                unknown: 0,
            },
            shared_targets: vec![SharedTarget {
                target: "/shared.txt".to_owned(),
                sources: vec!["/x.txt".to_owned(), "/y.txt".to_owned()],
            }],
        };

        let mut buf = Vec::new();
        let res = write_compare_summary(&mut buf, &report, 1);
        assert!(res.is_ok());
        let rendered = String::from_utf8(buf).unwrap_or_default();
        assert!(rendered.contains(
            "1,000 files checked  ✓ 600 identical  ↪ 380 relocated  ! 10 modified  ✗ 10 missing"
        ));
        assert!(rendered.contains("Modified (1):\n  ! /diff.txt"));
        assert!(rendered.contains("Missing (1):\n  ✗ /gone.txt"));
        assert!(rendered
            .contains("Relocated (2):\n  ↪ /moved-1.txt -> /sub/new-1.txt\n  ... and 1 more"));
        assert!(rendered.contains("1 target path(s) matched multiple source files"));
        assert!(rendered.contains("--json"));
    }
}
