use super::{create_dir_platform, query_file_id_platform, FileId, OpsError, VfsPath};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Read},
    path::PathBuf,
    sync::{Arc, Mutex},
    time::SystemTime,
};

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) struct Node {
    pub(super) id: FileId,
    born: Option<SystemTime>,
    modified: SystemTime,
    pub(super) digest: Option<[u8; 32]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) usn: Option<i64>,
}
pub(super) type Manifest = BTreeMap<String, Node>;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Created {
    path: VfsPath,
    parent: FileId,
    saved: VfsPath,
    #[serde(default)]
    pub(super) source: Option<VfsPath>,
    manifest: Arc<Mutex<Manifest>>,
}

fn unsafe_path(p: &VfsPath) -> OpsError {
    OpsError::Unsafe(format!("identity, content or children changed: {p}"))
}

pub(super) fn native(p: &VfsPath) -> Result<PathBuf, OpsError> {
    #[cfg(windows)]
    let path =
        PathBuf::from(os_win::path::to_extended_win32_path(p).ok_or_else(|| unsafe_path(p))?);
    #[cfg(not(windows))]
    let path = PathBuf::from(p.to_platform_display(false));
    if !path.is_absolute() || p.is_virtual() {
        return Err(unsafe_path(p));
    }
    Ok(path)
}

fn plain(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Never hash a reparse point and never hydrate a cloud placeholder.  The recall
        // attributes are checked before a handle is opened so OneDrive/Files-On-Demand
        // content cannot be downloaded as a side effect of planning or comparing.
        if m.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
            return false;
        }
    }
    m.is_file() || m.is_dir()
}

pub(super) fn check_path(p: &VfsPath) -> Result<(), OpsError> {
    for a in native(p)?.ancestors() {
        #[cfg(target_os = "macos")]
        if matches!(a.to_str(), Some("/var" | "/tmp" | "/etc")) {
            continue;
        }
        if !plain(&fs::symlink_metadata(a)?) {
            return Err(unsafe_path(p));
        }
    }
    Ok(())
}

pub(super) fn check_destination(source: &VfsPath, dest: &VfsPath) -> Result<(), OpsError> {
    check_path(dest)?;
    check_path(source)?;
    if source.parent().is_none() || !core_vfs::valid_leaf(source.file_name()) {
        return Err(unsafe_path(source));
    }
    if fs::symlink_metadata(native(source)?)?.is_dir() {
        let src = identity(source)?;
        let mut current = Some(dest.clone());
        while let Some(dir) = current {
            if identity(&dir)? == src {
                return Err(unsafe_path(dest));
            }
            current = dir.parent();
        }
    }
    Ok(())
}
pub(super) fn identity(p: &VfsPath) -> Result<FileId, OpsError> {
    let id = query_file_id_platform(p)?;
    if id.object_id == 0 {
        return Err(unsafe_path(p));
    }
    Ok(id)
}

pub(super) fn snapshot(p: &VfsPath) -> Result<Manifest, OpsError> {
    scan(p, None, false)
}
pub(super) fn scan(
    p: &VfsPath,
    prior: Option<&Manifest>,
    indexed: bool,
) -> Result<Manifest, OpsError> {
    scan_observed(p, prior, indexed, &mut |_| {}, &mut || false)
}

pub(super) fn scan_observed(
    p: &VfsPath,
    prior: Option<&Manifest>,
    indexed: bool,
    on_entry: &mut impl FnMut(&str),
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Manifest, OpsError> {
    check_path(p)?;
    let mut stack = vec![(p.clone(), String::new())];
    let mut nodes = BTreeMap::new();
    let mut seen = std::collections::HashSet::new();
    while let Some((path, rel)) = stack.pop() {
        if cancelled() {
            return Err(OpsError::Cancelled);
        }
        let full = native(&path)?;
        let m = fs::symlink_metadata(&full)?;
        if !plain(&m) {
            return Err(unsafe_path(&path));
        }
        let id = identity(&path)?;
        if !seen.insert(id) {
            return Err(unsafe_path(&path));
        }
        let change_number = || {
            #[cfg(windows)]
            if indexed && m.is_file() {
                return os_win::guarded::file_usn(&full);
            }
            #[cfg(not(windows))]
            let _ = indexed;
            None
        };
        let usn = change_number();
        let cached = prior
            .and_then(|tree| tree.get(&rel))
            .filter(|old| {
                usn.is_some()
                    && old.usn == usn
                    && old.id == id
                    && old.born == m.created().ok()
                    && Some(old.modified) == m.modified().ok()
            })
            .and_then(|old| old.digest);
        let digest = if m.is_dir() {
            for entry in fs::read_dir(&full)? {
                if cancelled() {
                    return Err(OpsError::Cancelled);
                }
                let name = entry?
                    .file_name()
                    .into_string()
                    .map_err(|_| unsafe_path(&path))?;
                let next = path.join(&name);
                if native(&next)? != full.join(&name) {
                    return Err(unsafe_path(&path));
                }
                stack.push((next, format!("{rel}/{name}")));
            }
            None
        } else if cached.is_some() {
            cached
        } else {
            let mut hash = Sha256::new();
            let mut input = fs::File::open(&full)?;
            let mut buf = vec![0u8; 1024 * 1024];
            loop {
                if cancelled() {
                    return Err(OpsError::Cancelled);
                }
                let n = input.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hash.update(&buf[..n]);
            }
            Some(hash.finalize().into())
        };
        let end = fs::symlink_metadata(&full)?;
        if !plain(&end)
            || identity(&path)? != id
            || end.modified()? != m.modified()?
            || end.len() != m.len()
            || change_number() != usn
        {
            return Err(unsafe_path(&path));
        }
        nodes.insert(
            rel.clone(),
            Node {
                id,
                born: m.created().ok(),
                modified: m.modified()?,
                digest,
                usn,
            },
        );
        on_entry(&rel);
    }
    Ok(nodes)
}

impl std::ops::Deref for Created {
    type Target = VfsPath;
    fn deref(&self) -> &VfsPath {
        &self.path
    }
}

impl Created {
    pub fn path(&self) -> &VfsPath {
        &self.path
    }
    pub(super) fn capture(path: VfsPath, tree: Manifest) -> Result<Self, OpsError> {
        let parent = path.parent().ok_or_else(|| unsafe_path(&path))?;
        let saved = parent.join(&format!(".foliotrail-undo-{}", uuid::Uuid::new_v4()));
        Ok(Self {
            path,
            parent: identity(&parent)?,
            saved,
            source: None,
            manifest: Arc::new(Mutex::new(tree)),
        })
    }
    pub(super) fn publish(mut self, dst: VfsPath) -> Result<Self, OpsError> {
        self.check_parent()?;
        if self.path.parent() != dst.parent() {
            return Err(unsafe_path(&dst));
        }
        relocate_owned(&self, &self.path, &dst)?;
        self.path = dst;
        // The directory entry can inherit a tunneled creation time after publication.
        #[cfg(windows)]
        {
            let mut manifest = self.manifest.lock().map_err(|_| unsafe_path(&self.path))?;
            let root = manifest
                .get_mut("")
                .ok_or_else(|| unsafe_path(&self.path))?;
            if identity(&self.path)? != root.id {
                return Err(unsafe_path(&self.path));
            }
            root.born = fs::symlink_metadata(native(&self.path)?)?.created().ok();
        }
        Ok(self)
    }
    pub(super) fn copied(path: VfsPath, src: &VfsPath) -> Result<Self, OpsError> {
        let tree = snapshot(&path)?;
        let original = snapshot(src)?;
        if tree.len() != original.len()
            || tree.iter().any(|(name, node)| {
                !original
                    .get(name)
                    .is_some_and(|v| v.digest == node.digest && v.id != node.id)
            })
        {
            return Err(unsafe_path(&path));
        }
        let mut created = Self::capture(path, tree)?;
        created.source = Some(src.clone());
        Ok(created)
    }
    pub(super) fn file(path: VfsPath) -> Result<Self, OpsError> {
        let tree = snapshot(&path)?;
        if tree.get("").and_then(|n| n.digest).is_none() {
            return Err(unsafe_path(&path));
        }
        Self::capture(path, tree)
    }
    pub(super) fn empty(path: VfsPath) -> Result<Self, OpsError> {
        check_path(&path)?;
        if !fs::symlink_metadata(native(&path)?)?.is_dir()
            || fs::read_dir(native(&path)?)?.next().is_some()
        {
            return Err(unsafe_path(&path));
        }
        let tree = snapshot(&path)?;
        if tree.len() != 1 {
            return Err(unsafe_path(&path));
        }
        Self::capture(path, tree)
    }
    fn check_parent(&self) -> Result<(), OpsError> {
        let p = self.path.parent().ok_or_else(|| unsafe_path(&self.path))?;
        check_path(&p)?;
        if identity(&p)? != self.parent {
            return Err(unsafe_path(&p));
        }
        Ok(())
    }
    fn verify(&self, p: &VfsPath) -> Result<(), OpsError> {
        self.check_parent()?;
        let tree = self.manifest.lock().map_err(|_| unsafe_path(p))?;
        if snapshot(p)? != *tree {
            return Err(unsafe_path(p));
        }
        Ok(())
    }
    pub(super) fn undo_dir(&self) -> Result<(), OpsError> {
        self.check_parent()?;
        check_path(&self.path)?;
        let tree = self.manifest.lock().map_err(|_| unsafe_path(self))?;
        let root = tree.get("").ok_or_else(|| unsafe_path(self))?;
        let path = native(self)?;
        let m = fs::symlink_metadata(&path)?;
        if tree.len() != 1
            || root.digest.is_some()
            || !m.is_dir()
            || m.created().ok() != root.born
            || identity(self)? != root.id
            || fs::read_dir(&path)?.next().is_some()
        {
            return Err(unsafe_path(self));
        }
        #[cfg(windows)]
        os_win::guarded::remove_owned_empty(&path, root.id)?;
        #[cfg(not(windows))]
        {
            rename_exclusive(self, &self.saved)?;
            let remove = || -> Result<(), OpsError> {
                check_path(&self.saved)?;
                if identity(&self.saved)? != root.id {
                    return Err(unsafe_path(self));
                }
                fs::remove_dir(native(&self.saved)?)?;
                Ok(())
            };
            if let Err(err) = remove() {
                rename_exclusive(&self.saved, self)?;
                return Err(err);
            }
        }
        Ok(())
    }
    pub(super) fn redo_dir(&self) -> Result<(), OpsError> {
        self.check_parent()?;
        let mut tree = self.manifest.lock().map_err(|_| unsafe_path(self))?;
        if tree.len() != 1 || !tree.get("").is_some_and(|n| n.digest.is_none()) {
            return Err(unsafe_path(self));
        }
        create_dir_platform(self)?;
        let fresh = Self::empty(self.path.clone())?;
        *tree = fresh
            .manifest
            .lock()
            .map_err(|_| unsafe_path(self))?
            .clone();
        Ok(())
    }
}

fn relocate_owned(item: &Created, from: &VfsPath, to: &VfsPath) -> Result<(), OpsError> {
    let tree = item.manifest.lock().map_err(|_| unsafe_path(item))?;
    let id = tree.get("").ok_or_else(|| unsafe_path(item))?.id;
    if identity(from)? != id {
        return Err(unsafe_path(from));
    }
    #[cfg(windows)]
    os_win::guarded::rename_owned(&native(from)?, &native(to)?, id)?;
    #[cfg(not(windows))]
    rename_exclusive(from, to)?;
    Ok(())
}

#[cfg(not(windows))]
pub(super) fn rename_exclusive(from: &VfsPath, to: &VfsPath) -> Result<(), OpsError> {
    #[cfg(windows)]
    os_win::rename_path_sync(from, to).map_err(|e| super::map_win_err(from, e))?;
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        use rustix::fs::{renameat_with, RenameFlags, CWD};
        renameat_with(CWD, native(from)?, CWD, native(to)?, RenameFlags::NOREPLACE)
            .map_err(io::Error::from)?;
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    return Err(unsafe_path(from));
    Ok(())
}

pub(super) fn relocate(items: &[Created], redo: bool) -> Result<(), OpsError> {
    let mut steps = Vec::new();
    for item in items {
        let (from, to) = if redo {
            (&item.saved, &item.path)
        } else {
            (&item.path, &item.saved)
        };
        item.verify(from)?;
        if !matches!(fs::symlink_metadata(native(to)?),Err(e) if e.kind()==io::ErrorKind::NotFound)
        {
            return Err(unsafe_path(to));
        }
        steps.push((item, from, to));
    }
    let mut committed = 0;
    let result = (|| {
        for (item, from, to) in &steps {
            item.verify(from)?;
            relocate_owned(item, from, to)?;
            committed += 1;
            item.verify(to)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let mut stranded = Vec::new();
        for (item, from, to) in steps[..committed].iter().rev() {
            if relocate_owned(item, to, from).is_err() {
                stranded.push(to.to_string())
            }
        }
        if !stranded.is_empty() {
            return Err(OpsError::Unsafe(format!(
                "retained for manual recovery: {stranded:?}"
            )));
        }
    }
    result
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct MoveProof {
    from: VfsPath,
    to: VfsPath,
    first_parent: FileId,
    second_parent: FileId,
    tree: Manifest,
}

impl MoveProof {
    fn parent(path: &VfsPath) -> Result<FileId, OpsError> {
        let parent = path.parent().ok_or_else(|| unsafe_path(path))?;
        check_path(&parent)?;
        identity(&parent)
    }
    pub(super) fn capture(from: &VfsPath, to: &VfsPath) -> Result<Self, OpsError> {
        Ok(Self {
            from: from.clone(),
            to: to.clone(),
            first_parent: Self::parent(from)?,
            second_parent: Self::parent(to)?,
            tree: snapshot(to)?,
        })
    }
    // NTFS can inherit the old birth time of a reused destination name.
    // Only refresh that root field immediately after our own successful rename.
    #[cfg(windows)]
    pub(super) fn after_move(&mut self, redo: bool) -> Result<(), OpsError> {
        let path = if redo { &self.to } else { &self.from };
        let actual = snapshot(path)?;
        if let (Some(old), Some(new)) = (self.tree.get_mut(""), actual.get("")) {
            old.born = new.born;
        }
        if self.tree != actual {
            return Err(unsafe_path(path));
        }
        Ok(())
    }
    pub(super) fn verify(&self, redo: bool) -> Result<(), OpsError> {
        let current = if redo { &self.from } else { &self.to };
        if Self::parent(&self.from)? != self.first_parent
            || Self::parent(&self.to)? != self.second_parent
            || snapshot(current)? != self.tree
        {
            return Err(unsafe_path(current));
        }
        Ok(())
    }
}
