//! Strictly owned temporary PNG storage for the dialog assistant.
//!
//! Every file lives in a dedicated directory and has a `ft-dialog-*.png` name. Cleanup
//! only removes plain files with that prefix; unrelated files, folders and links are left
//! untouched. Files are retained for a day so a drop target can still read them after the
//! assistant closes.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const PREFIX: &str = "ft-dialog-";
static SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub const DEFAULT_MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// The per-user application-data directory used by default. On Windows this is under
/// `%LOCALAPPDATA%`, which inherits the current user's profile ACL.
pub fn default_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|base| base.join("FolioTrail").join("dialog-assistant-png"))
        .unwrap_or_else(|| std::env::temp_dir().join("FolioTrail-dialog-assistant-png"))
}

#[derive(Debug, Clone)]
pub struct TempPngStore {
    root: PathBuf,
    created: Vec<PathBuf>,
}

impl TempPngStore {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            created: Vec::new(),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn owns(&self, path: &Path) -> bool {
        self.created.iter().any(|owned| owned == path)
    }

    pub fn created_count(&self) -> usize {
        self.created.len()
    }

    fn ensure_root(&self) -> io::Result<()> {
        match fs::symlink_metadata(&self.root) {
            Ok(meta) => {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(io::Error::other(
                        "temporary PNG root is not a plain directory",
                    ));
                }
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    if meta.file_attributes() & 0x400 != 0 {
                        return Err(io::Error::other(
                            "temporary PNG root must not be a reparse point",
                        ));
                    }
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    fs::DirBuilder::new()
                        .recursive(true)
                        .mode(0o700)
                        .create(&self.root)?;
                }
                #[cfg(not(unix))]
                fs::create_dir_all(&self.root)?;
            }
            Err(error) => return Err(error),
        }
        Ok(())
    }

    fn next_name() -> String {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        format!("{PREFIX}{}-{stamp}-{sequence}.png", std::process::id())
    }

    /// Writes a freshly-created PNG. Existing files are never replaced: each attempt uses
    /// `create_new`, and a name collision is retried with a new unique name.
    pub fn create_png(&mut self, bytes: &[u8]) -> io::Result<PathBuf> {
        if bytes.is_empty() || bytes.len() > 64 * 1024 * 1024 {
            return Err(io::Error::other("temporary PNG is empty or too large"));
        }
        self.ensure_root()?;
        for _ in 0..16 {
            let path = self.root.join(Self::next_name());
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&path) {
                Ok(mut file) => {
                    file.write_all(bytes)?;
                    file.sync_all()?;
                    self.created.push(path.clone());
                    return Ok(path);
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other(
            "could not allocate a unique temporary PNG",
        ))
    }

    /// Removes only a file this store created and still owns.
    pub fn remove_owned(&mut self, path: &Path) -> io::Result<bool> {
        if !self.owns(path) {
            return Ok(false);
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return Ok(false);
        };
        if path.parent() != Some(self.root.as_path())
            || !name.starts_with(PREFIX)
            || !name.ends_with(".png")
        {
            return Ok(false);
        }
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_file() => {
                fs::remove_file(path)?;
            }
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        self.created.retain(|owned| owned != path);
        Ok(true)
    }

    /// Deletes expired files from this store's own namespace only. Unrelated files,
    /// subdirectories and links are never touched.
    pub fn cleanup_expired(&mut self, now: SystemTime, max_age: Duration) -> io::Result<usize> {
        match fs::symlink_metadata(&self.root) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
            Ok(_) => return Ok(0),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
            Err(error) => return Err(error),
        }
        let mut removed = 0usize;
        for entry in fs::read_dir(&self.root)? {
            let Ok(entry) = entry else { continue };
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !name.starts_with(PREFIX) || !name.ends_with(".png") {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.file_type().is_file() {
                continue;
            }
            let Ok(modified) = meta.modified() else {
                continue;
            };
            let expired = match now.duration_since(modified) {
                Ok(age) => age >= max_age,
                Err(_) => false,
            };
            if expired && fs::remove_file(&path).is_ok() {
                removed += 1;
                self.created.retain(|owned| owned != &path);
            }
        }
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_unique_owned_files_and_cleans_only_its_namespace() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("owned-png");
        let mut store = TempPngStore::new(root.clone());
        let first = store.create_png(b"first")?;
        let second = store.create_png(b"second")?;
        assert_ne!(first, second);
        assert_eq!(fs::read(&first)?, b"first");
        assert_eq!(fs::read(&second)?, b"second");
        assert!(store.owns(&first));
        assert_eq!(store.created_count(), 2);

        let foreign = root.join("someone-else.png");
        fs::write(&foreign, b"foreign")?;
        let unrelated = root.join("notes.txt");
        fs::write(&unrelated, b"notes")?;
        #[cfg(unix)]
        let link = root.join("ft-dialog-link.png");
        #[cfg(unix)]
        std::os::unix::fs::symlink(&foreign, &link)?;

        let now = SystemTime::now();
        assert_eq!(store.cleanup_expired(now, Duration::from_secs(60 * 60))?, 0);
        let old = now + Duration::from_secs(48 * 60 * 60);
        assert!(store.cleanup_expired(old, DEFAULT_MAX_AGE)? >= 2);
        assert!(!first.exists());
        assert!(!second.exists());
        assert!(foreign.exists());
        assert!(unrelated.exists());
        #[cfg(unix)]
        assert!(fs::symlink_metadata(&link).is_ok());

        let mine = store.create_png(b"mine")?;
        assert!(!store.remove_owned(&foreign)?);
        assert!(foreign.exists());
        assert!(store.remove_owned(&mine)?);
        assert!(!mine.exists());
        assert!(!store.remove_owned(&mine)?);
        Ok(())
    }

    #[test]
    fn refuses_symlink_root_and_oversized_payload() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let real = temp.path().join("real");
        fs::create_dir(&real)?;
        #[cfg(unix)]
        {
            let link = temp.path().join("link");
            std::os::unix::fs::symlink(&real, &link)?;
            let mut store = TempPngStore::new(link);
            assert!(store.create_png(b"payload").is_err());
        }
        let mut store = TempPngStore::new(temp.path().join("normal"));
        assert!(store.create_png(&[]).is_err());
        assert!(store.create_png(&vec![0u8; 64 * 1024 * 1024 + 1]).is_err());
        Ok(())
    }
}
