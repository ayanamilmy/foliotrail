//! Pure-Rust (`#![forbid(unsafe_code)]`) Archive VFS adapter supporting `.zip`, `.jar`, `.whl`,
//! `.epub`, `.tar`, `.tgz`, and `.tar.gz` as browsable first-class directories (`ARC-01`).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};

use core_model::{
    CloudStatus, DirectorySnapshot, DirectorySnapshotBuilder, EntryFlags, EntryKind, FileId,
    SnapshotEntryInput, VfsPath,
};
use flate2::read::GzDecoder;

use crate::VfsError;

#[derive(Debug, Clone)]
struct ArchiveChild {
    is_dir: bool,
    size: u64,
    modified_ns: i64,
}

/// Lists direct children of an archive VFS path (`archive:///path/to/foo.zip!/inner/dir`).
pub(crate) fn list_archive_dir_sync(
    path: &VfsPath,
    cancel: &AtomicBool,
) -> Result<DirectorySnapshot, VfsError> {
    let Some(host) = path.archive_host_path() else {
        return Err(VfsError::InvalidPath(path.as_canonical_string()));
    };
    let inner_prefix = path.archive_inner_path().unwrap_or_default();
    let prefix = normalize_prefix(&inner_prefix);

    let host_os = host.to_platform_display(false);
    let lower = host_os.to_ascii_lowercase();

    let children = if external(&lower) {
        let listing = run_reader(&host_os, None, 32 * 1024 * 1024, cancel)?;
        let mut children = BTreeMap::new();
        for entry in std::str::from_utf8(&listing)
            .map_err(|_| VfsError::InvalidPath(host_os.clone()))?
            .lines()
        {
            if entry == "." || entry == "./" {
                continue;
            }
            let name = entry.trim_start_matches("./").trim_end_matches('/');
            if name.split('/').any(|s| !crate::valid_leaf(s)) {
                continue;
            }
            record_archive_entry(&mut children, entry, entry.ends_with('/'), 0, 0, &prefix);
        }
        children
    } else if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        list_tar_gz(&host_os, &prefix, cancel)?
    } else if lower.ends_with(".tar") {
        list_tar(&host_os, &prefix, cancel)?
    } else {
        list_zip(&host_os, &prefix, cancel)?
    };

    let mut builder = DirectorySnapshotBuilder::with_capacity(path.clone(), children.len());
    for (name, child) in children {
        let flags = if name.starts_with('.') {
            EntryFlags::HIDDEN
        } else {
            EntryFlags::empty()
        };
        builder.push(SnapshotEntryInput {
            name: &name,
            file_id: FileId::INVALID,
            kind: if child.is_dir {
                EntryKind::Directory
            } else {
                EntryKind::File
            },
            size: child.size,
            modified_ns: child.modified_ns,
            created_ns: 0,
            flags,
            cloud_status: CloudStatus::Local,
        });
    }
    Ok(builder.build())
}

/// Reads up to `max_bytes` from a file inside a browsable archive without extracting to disk.
pub fn read_archive_entry_head_sync(path: &VfsPath, max_bytes: usize) -> Result<Vec<u8>, VfsError> {
    let Some(host) = path.archive_host_path() else {
        return Err(VfsError::InvalidPath(path.as_canonical_string()));
    };
    let target_inner = path.archive_inner_path().unwrap_or_default();
    let target_norm = normalize_entry_name(&target_inner);
    if target_norm.is_empty() {
        return Err(VfsError::InvalidPath(path.as_canonical_string()));
    }

    let host_os = host.to_platform_display(false);
    let lower = host_os.to_ascii_lowercase();

    if external(&lower) {
        if target_norm.contains(['*', '?', '[', ']'])
            || target_norm.split('/').any(|s| !crate::valid_leaf(s))
        {
            return Err(VfsError::InvalidPath(target_norm));
        }
        return run_reader(
            &host_os,
            Some(&target_norm),
            max_bytes.min(8 * 1024 * 1024),
            &AtomicBool::new(false),
        );
    }
    if lower.ends_with(".tar.gz") || lower.ends_with(".tgz") {
        let file = open_file(&host_os)?;
        let gz = GzDecoder::new(file);
        read_tar_entry_head(gz, &target_norm, max_bytes)
    } else if lower.ends_with(".tar") {
        let file = open_file(&host_os)?;
        read_tar_entry_head(file, &target_norm, max_bytes)
    } else {
        let file = open_file(&host_os)?;
        let mut archive = zip::ZipArchive::new(file).map_err(|e| VfsError::Os {
            code: 0,
            message: format!("Archive open failed: {e}"),
        })?;
        for idx in 0..archive.len() {
            let Ok(mut entry) = archive.by_index(idx) else {
                continue;
            };
            if entry.is_dir() {
                continue;
            }
            if normalize_entry_name(entry.name()) == target_norm {
                let mut out = Vec::with_capacity(max_bytes.min(16_384));
                let mut limited = entry.by_ref().take(max_bytes as u64);
                limited.read_to_end(&mut out).map_err(|e| VfsError::Os {
                    code: e.raw_os_error().unwrap_or(0) as u32,
                    message: e.to_string(),
                })?;
                return Ok(out);
            }
        }
        Err(VfsError::InvalidPath(path.as_canonical_string()))
    }
}

fn external(name: &str) -> bool {
    [".7z", ".rar", ".iso"].iter().any(|e| name.ends_with(e))
}
#[cfg(windows)]
fn reader() -> std::process::Command {
    os_win::archive_reader()
}
#[cfg(target_os = "macos")]
fn reader() -> std::process::Command {
    std::process::Command::new("/usr/bin/tar")
}
#[cfg(not(any(windows, target_os = "macos")))]
fn reader() -> std::process::Command {
    std::process::Command::new("/usr/bin/bsdtar")
}

// No shell, no extraction to disk, no inherited stdin or password prompts.
fn run_reader(
    host: &str,
    entry: Option<&str>,
    limit: usize,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, VfsError> {
    use std::{
        process::Stdio,
        time::{Duration, Instant},
    };
    let failure = |msg: &str| VfsError::Os {
        code: 0,
        message: format!("bsdtar: {msg}"),
    };
    if cancel.load(Ordering::Relaxed) {
        return Err(VfsError::Cancelled);
    }
    let mut cmd = reader();
    cmd.arg(if entry.is_some() { "-xOf" } else { "-tf" })
        .arg(host);
    if let Some(name) = entry {
        cmd.arg("--").arg(name);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| failure(&e.to_string()))?;
    let Some(pipe) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(failure("pipe unavailable"));
    };
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        pipe.take(limit as u64 + 1)
            .read_to_end(&mut buf)
            .map(|_| buf)
    });
    let start = Instant::now();
    let status = loop {
        if let Ok(Some(status)) = child.try_wait() {
            break status;
        }
        if start.elapsed() >= Duration::from_secs(8) || cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            return Err(if cancel.load(Ordering::Relaxed) {
                VfsError::Cancelled
            } else {
                failure("timeout")
            });
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let data = reader
        .join()
        .map_err(|_| failure("read failed"))?
        .map_err(|e| failure(&e.to_string()))?;
    if cancel.load(Ordering::Relaxed) {
        return Err(VfsError::Cancelled);
    }
    if data.len() > limit && entry.is_some() {
        return Ok(data[..limit].to_vec());
    }
    if !status.success() || data.len() > limit {
        return Err(failure("unsupported, damaged, oversized or timed out"));
    }
    Ok(data)
}
fn read_tar_entry_head<R: Read>(
    reader: R,
    target_norm: &str,
    max_bytes: usize,
) -> Result<Vec<u8>, VfsError> {
    let mut archive = tar::Archive::new(reader);
    let entries = archive.entries().map_err(|e| VfsError::Os {
        code: 0,
        message: format!("TAR read failed: {e}"),
    })?;
    for entry_res in entries {
        let Ok(mut entry) = entry_res else {
            continue;
        };
        let Ok(p) = entry.path() else {
            continue;
        };
        let norm = normalize_entry_name(&p.to_string_lossy());
        if norm == target_norm {
            let mut out = Vec::with_capacity(max_bytes.min(16_384));
            let mut limited = entry.by_ref().take(max_bytes as u64);
            limited.read_to_end(&mut out).map_err(|e| VfsError::Os {
                code: e.raw_os_error().unwrap_or(0) as u32,
                message: e.to_string(),
            })?;
            return Ok(out);
        }
    }
    Err(VfsError::InvalidPath(target_norm.to_owned()))
}

fn open_file(path: &str) -> Result<File, VfsError> {
    File::open(path).map_err(|e| VfsError::Os {
        code: e.raw_os_error().unwrap_or(0) as u32,
        message: e.to_string(),
    })
}

fn normalize_prefix(raw: &str) -> String {
    let trimmed = raw.trim_matches('/');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}/")
    }
}

fn normalize_entry_name(raw: &str) -> String {
    raw.replace('\\', "/")
        .trim_start_matches("./")
        .trim_matches('/')
        .to_owned()
}

fn record_archive_entry(
    children: &mut BTreeMap<String, ArchiveChild>,
    raw_name: &str,
    explicit_dir: bool,
    size: u64,
    modified_ns: i64,
    prefix: &str,
) {
    let normalized = normalize_entry_name(raw_name);
    if normalized.is_empty() {
        return;
    }
    // Skip macOS AppleDouble resource fork noise inside ZIPs if at top level only? No, let Hidden filter handle dotfiles.
    let remainder = if prefix.is_empty() {
        normalized.as_str()
    } else if let Some(rest) = normalized.strip_prefix(prefix) {
        rest
    } else {
        return;
    };

    if remainder.is_empty() {
        return;
    }

    if let Some(slash) = remainder.find('/') {
        let dir_name = &remainder[..slash];
        if dir_name.is_empty() || dir_name == "." || dir_name == ".." {
            return;
        }
        let entry = children
            .entry(dir_name.to_owned())
            .or_insert_with(|| ArchiveChild {
                is_dir: true,
                size: 0,
                modified_ns,
            });
        entry.is_dir = true;
        if !explicit_dir {
            entry.size = entry.size.saturating_add(size);
        }
    } else {
        if remainder == "." || remainder == ".." {
            return;
        }
        children
            .entry(remainder.to_owned())
            .and_modify(|existing| {
                if explicit_dir {
                    existing.is_dir = true;
                } else {
                    existing.size = size;
                }
                if modified_ns > existing.modified_ns {
                    existing.modified_ns = modified_ns;
                }
            })
            .or_insert(ArchiveChild {
                is_dir: explicit_dir,
                size: if explicit_dir { 0 } else { size },
                modified_ns,
            });
    }
}

fn list_zip(
    host_os: &str,
    prefix: &str,
    cancel: &AtomicBool,
) -> Result<BTreeMap<String, ArchiveChild>, VfsError> {
    let file = open_file(host_os)?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| VfsError::Os {
        code: 0,
        message: format!("Invalid ZIP archive: {e}"),
    })?;
    let mut children = BTreeMap::new();
    for idx in 0..archive.len() {
        if cancel.load(Ordering::Relaxed) {
            return Err(VfsError::Cancelled);
        }
        let Ok(entry) = archive.by_index_raw(idx) else {
            continue;
        };
        let is_dir = entry.is_dir() || entry.name().ends_with('/');
        let size = entry.size();
        let mtime_ns = entry
            .last_modified()
            .map(dos_datetime_to_unix_ns)
            .unwrap_or(0);
        record_archive_entry(&mut children, entry.name(), is_dir, size, mtime_ns, prefix);
    }
    Ok(children)
}

fn list_tar(
    host_os: &str,
    prefix: &str,
    cancel: &AtomicBool,
) -> Result<BTreeMap<String, ArchiveChild>, VfsError> {
    let file = open_file(host_os)?;
    list_tar_reader(file, prefix, cancel)
}

fn list_tar_gz(
    host_os: &str,
    prefix: &str,
    cancel: &AtomicBool,
) -> Result<BTreeMap<String, ArchiveChild>, VfsError> {
    let file = open_file(host_os)?;
    let gz = GzDecoder::new(file);
    list_tar_reader(gz, prefix, cancel)
}

fn list_tar_reader<R: Read>(
    reader: R,
    prefix: &str,
    cancel: &AtomicBool,
) -> Result<BTreeMap<String, ArchiveChild>, VfsError> {
    let mut archive = tar::Archive::new(reader);
    let entries = archive.entries().map_err(|e| VfsError::Os {
        code: 0,
        message: format!("Invalid TAR archive: {e}"),
    })?;
    let mut children = BTreeMap::new();
    for entry_res in entries {
        if cancel.load(Ordering::Relaxed) {
            return Err(VfsError::Cancelled);
        }
        let Ok(entry) = entry_res else {
            continue;
        };
        let Ok(p) = entry.path() else {
            continue;
        };
        let header = entry.header();
        let is_dir = header.entry_type().is_dir();
        let size = header.size().unwrap_or(0);
        let mtime_ns = header
            .mtime()
            .ok()
            .and_then(|s| i64::try_from(s).ok())
            .map(|s| s.saturating_mul(1_000_000_000))
            .unwrap_or(0);
        record_archive_entry(
            &mut children,
            &p.to_string_lossy(),
            is_dir,
            size,
            mtime_ns,
            prefix,
        );
    }
    Ok(children)
}

fn dos_datetime_to_unix_ns(dt: zip::DateTime) -> i64 {
    // Civil date to days since 1970-01-01 (Howard Hinnant algorithm).
    let year = i64::from(dt.year());
    let month = i64::from(dt.month());
    let day = i64::from(dt.day());
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = days * 86_400
        + i64::from(dt.hour()) * 3600
        + i64::from(dt.minute()) * 60
        + i64::from(dt.second());
    secs.saturating_mul(1_000_000_000)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    #[test]
    #[cfg(windows)]
    fn libarchive_fixtures() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join("sample"), b"data")?;
        for (format, ext) in [("7zip", "7z"), ("iso9660", "iso")] {
            let file = dir.path().join(format!("test.{ext}"));
            assert!(reader()
                .current_dir(dir.path())
                .arg("-cf")
                .arg(&file)
                .args(["--format", format, "sample"])
                .status()?
                .success());
            let root = VfsPath::archive_root(&VfsPath::from_raw(&file.to_string_lossy()));
            let list = list_archive_dir_sync(&root, &AtomicBool::new(false))?;
            assert_eq!(list.len(), 1);
            assert_eq!(
                read_archive_entry_head_sync(&root.join("sample"), 2)?,
                b"da"
            );
            assert!(list_archive_dir_sync(&root, &AtomicBool::new(true)).is_err());
        }
        Ok(())
    }
    #[test]
    fn browses_nested_zip_and_reads_entry_head() -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let zip_path = tmp.path().join("demo.zip");
        {
            let file = File::create(&zip_path)?;
            let mut writer = zip::ZipWriter::new(file);
            let opts = zip::write::SimpleFileOptions::default();
            writer.start_file("src/main.rs", opts)?;
            writer.write_all(b"fn main() { println!(\"hello\"); }\n")?;
            writer.start_file("README.md", opts)?;
            writer.write_all(b"# Demo\n")?;
            writer.finish()?;
        }

        let host = VfsPath::from_raw(&zip_path.to_string_lossy());
        let root = VfsPath::archive_root(&host);
        let cancel = AtomicBool::new(false);

        let snap_root = list_archive_dir_sync(&root, &cancel)?;
        assert_eq!(snap_root.len(), 2);

        let snap_src = list_archive_dir_sync(&root.join("src"), &cancel)?;
        assert_eq!(snap_src.len(), 1);
        assert_eq!(snap_src.name(0), "main.rs");

        let head = read_archive_entry_head_sync(&root.join("src").join("main.rs"), 1024)?;
        assert!(String::from_utf8_lossy(&head).contains("fn main()"));
        Ok(())
    }
}
