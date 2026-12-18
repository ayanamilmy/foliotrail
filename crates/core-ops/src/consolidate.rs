//! Offline source manifests and copy-only, non-overwriting consolidation.
use super::{
    receipt::{self, identity, native, snapshot, Manifest},
    Created, OpsError, VfsPath,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, File},
    io::{Read, Write},
    path::Path,
};

type Result<T> = std::result::Result<T, OpsError>;
fn refuse(reason: impl Into<String>) -> OpsError {
    OpsError::Unsafe(reason.into())
}
#[derive(Serialize, Deserialize, PartialEq, Debug)]
pub struct Inventory {
    pub root: String,
    tree: Manifest,
}
pub fn index(root: &str) -> Result<Inventory> {
    let p = VfsPath::from_raw(root);
    let tree = receipt::scan(&p, None, true)?;
    if !tree.get("").is_some_and(|n| n.digest.is_none()) {
        return Err(refuse("select a directory"));
    }
    Ok(Inventory {
        root: p.to_string(),
        tree,
    })
}
#[derive(Serialize, Deserialize, PartialEq, Debug)]
pub struct Plan {
    pub target: String,
    parent: core_model::FileId,
    pub sources: Vec<Inventory>,
    pub outputs: BTreeMap<String, Vec<(usize, String)>>,
    pub conflicts: Vec<String>,
    pub bytes: u64,
}
fn legal(s: &str) -> bool {
    let stem = s
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_uppercase();
    core_vfs::valid_leaf(s)
        && s.len() <= 255
        && !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        )
        && !["COM", "LPT"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|n| n.chars().count() == 1 && "123456789¹²³".contains(n))
        })
}
fn child(p: &VfsPath, rel: &str) -> VfsPath {
    rel.split('/')
        .filter(|s| !s.is_empty())
        .fold(p.clone(), |d, s| d.join(s))
}
pub fn plan(target: &str, roots: &[String]) -> Result<Plan> {
    let dst = VfsPath::from_raw(target);
    let parent = dst.parent().ok_or_else(|| refuse(target))?;
    if roots.is_empty() || !legal(dst.file_name()) || native(&dst)?.try_exists()? {
        return Err(refuse("need sources and a new legal target"));
    }
    receipt::check_path(&parent)?;
    let mut result = Plan {
        target: dst.to_string(),
        parent: identity(&parent)?,
        sources: vec![],
        outputs: BTreeMap::new(),
        conflicts: vec![],
        bytes: 0,
    };
    let mut taken: BTreeMap<String, (String, Option<[u8; 32]>)> = BTreeMap::new();
    for (i, root) in roots.iter().enumerate() {
        receipt::check_destination(&VfsPath::from_raw(root), &parent)?;
        let inv = index(root)?;
        let mut dirs = BTreeMap::from([(String::new(), String::new())]);
        for (rel, node) in inv.tree.iter().filter(|(k, _)| !k.is_empty()) {
            let (base, name) = rel.rsplit_once('/').ok_or_else(|| refuse(rel))?;
            if !legal(name) {
                return Err(refuse(format!("illegal destination name: {rel}")));
            }
            let prefix = dirs.get(base).ok_or_else(|| refuse(base))?;
            let mut out = format!("{prefix}/{name}");
            let mut serial = 1;
            while let Some((existing, digest)) = taken.get(&out.to_lowercase()) {
                if existing == &out && digest == &node.digest {
                    if digest.is_some() {
                        result.conflicts.push(format!("identical: {rel}"))
                    }
                    break;
                }
                serial += 1;
                let reason = if existing != &out {
                    "case"
                } else {
                    "different"
                };
                let (stem, ext) = match name.rsplit_once('.') {
                    Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
                    _ => (name, String::new()),
                };
                out = format!("{prefix}/{stem} ({serial}){ext}");
                if !legal(out.rsplit('/').next().unwrap_or_default()) {
                    return Err(refuse(rel));
                }
                result.conflicts.push(format!("{reason}: {rel} -> {out}"));
            }
            if node.digest.is_none() {
                dirs.insert(rel.clone(), out.clone());
            }
            if taken
                .insert(out.to_lowercase(), (out.clone(), node.digest))
                .is_none()
            {
                result.bytes = result
                    .bytes
                    .checked_add(if node.digest.is_some() {
                        fs::metadata(native(&child(&VfsPath::from_raw(root), rel))?)?.len()
                    } else {
                        0
                    })
                    .ok_or_else(|| refuse("size overflow"))?;
            }
            result
                .outputs
                .entry(out)
                .or_default()
                .push((i, rel.clone()));
        }
        result.sources.push(inv);
    }
    Ok(result)
}

impl Inventory {
    pub fn refresh_at(&self, root: &str) -> Result<Self> {
        let path = VfsPath::from_raw(root);
        receipt::check_path(&path)?;
        let id = identity(&path)?;
        if self.tree.get("").map(|n| n.id) != Some(id) {
            return Err(refuse("volume or directory identity changed"));
        }
        let tree = receipt::scan(&path, Some(&self.tree), true)?;
        if tree.get("").map(|n| n.id) != Some(id) {
            return Err(refuse("root changed while indexing"));
        }
        Ok(Self {
            root: path.to_string(),
            tree,
        })
    }
    pub fn change_numbers(&self) -> usize {
        self.tree.values().filter(|n| n.usn.is_some()).count()
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.tree.keys().map(String::as_str)
    }
    pub fn audit(&self, backup: &Self) -> Result<BTreeMap<String, String>> {
        let mut report = BTreeMap::new();
        let now = index(&self.root)?;
        let copy = index(&backup.root)?;
        let stale = copy != *backup;
        let mut hashes = std::collections::HashMap::new();
        for (name, node) in &copy.tree {
            if let Some(digest) = node.digest {
                if backup.tree.get(name) == Some(node) {
                    hashes
                        .entry(digest)
                        .or_insert_with(Vec::new)
                        .push((name, node.id));
                }
            }
        }
        for (name, node) in &now.tree {
            if let Some(hash) = node.digest {
                let status = if self.tree.get(name) != Some(node) {
                    "stale".into()
                } else if let Some((path, _)) = hashes
                    .get(&hash)
                    .and_then(|v| v.iter().find(|(_, id)| id != &node.id))
                {
                    format!("verified: {path}")
                } else if stale {
                    "unknown: backup index stale".into()
                } else {
                    "no independent copy".into()
                };
                report.insert(name.clone(), status);
            }
        }
        for (name, node) in &self.tree {
            if node.digest.is_some() && !now.tree.contains_key(name) {
                report.insert(name.clone(), "missing or stale".into());
            }
        }
        Ok(report)
    }
}
fn copy_stream(
    src: &Path,
    out: &Path,
    prior: Option<&Path>,
    mut progress: impl FnMut(u64) -> Result<()>,
) -> Result<u64> {
    let mut input = File::open(src)?;
    let mut output = File::create_new(out)?;
    let mut buf = vec![0u8; 1024 * 1024];
    let mut reused = 0;
    if let Some(old) = prior {
        let mut part = File::open(old)?;
        let mut cmp = vec![0u8; buf.len()];
        loop {
            let n = part.read(&mut buf)?;
            if n == 0 {
                break;
            }
            input.read_exact(&mut cmp[..n])?;
            if buf[..n] != cmp[..n] {
                return Err(refuse("partial prefix corrupt; retry without checkpoint"));
            }
            output.write_all(&buf[..n])?;
            reused += n as u64;
            progress(n as u64)?;
        }
    }
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        output.write_all(&buf[..n])?;
        progress(n as u64)?;
    }
    output.sync_all()?;
    Ok(reused)
}
impl Plan {
    fn refresh(&self) -> Result<()> {
        let roots = self
            .sources
            .iter()
            .map(|s| s.root.clone())
            .collect::<Vec<_>>();
        if plan(&self.target, &roots).as_ref().ok() != Some(self) {
            return Err(refuse("source or destination changed; preview again"));
        }
        Ok(())
    }
    pub async fn available(&self) -> Result<u64> {
        let parent = VfsPath::from_raw(&self.target)
            .parent()
            .ok_or_else(|| refuse(&self.target))?;
        let (free, _) = core_vfs::LocalVfs::new()
            .query_volume_space(&parent)
            .await
            .ok_or_else(|| refuse("free space unknown"))?;
        if free < self.bytes {
            return Err(refuse("insufficient free space"));
        }
        Ok(free)
    }
    fn check_output(&self, tree: &Manifest) -> Result<()> {
        if tree.len() != self.outputs.len() + 1 {
            return Err(refuse("unexpected output entries"));
        }
        let ids = self
            .sources
            .iter()
            .flat_map(|inv| inv.tree.values().map(|n| n.id))
            .collect::<HashSet<_>>();
        for (rel, refs) in &self.outputs {
            let node = tree.get(rel).ok_or_else(|| refuse(rel))?;
            if ids.contains(&node.id)
                || refs.is_empty()
                || refs.iter().any(|(i, name)| {
                    self.sources
                        .get(*i)
                        .and_then(|s| s.tree.get(name))
                        .map(|n| n.digest)
                        != Some(node.digest)
                })
            {
                return Err(refuse(rel));
            }
        }
        Ok(())
    }
    pub fn verify(&self) -> Result<()> {
        for src in &self.sources {
            if index(&src.root)? != *src {
                return Err(refuse("source changed; preview again"));
            }
        }
        self.check_output(&snapshot(&VfsPath::from_raw(&self.target))?)
    }
    pub async fn execute(
        &self,
        prior: Option<&str>,
        mut notify: impl FnMut(&VfsPath, u64) -> Result<()>,
    ) -> Result<(Created, u64)> {
        self.refresh()?;
        self.available().await?;
        let target = VfsPath::from_raw(&self.target);
        let parent = target.parent().ok_or_else(|| refuse(&self.target))?;
        let old = prior.map(VfsPath::from_raw);
        if let Some(p) = &old {
            if p.parent() != Some(parent.clone()) || !p.file_name().starts_with(".foliotrail-part-")
            {
                return Err(refuse("invalid checkpoint"));
            }
            receipt::check_path(p)?;
        }
        let stage = parent.join(&format!(".foliotrail-part-{}", uuid::Uuid::new_v4()));
        fs::create_dir(native(&stage)?)?;
        let stage_id = identity(&stage)?;
        let mut done = 0;
        let mut reused = 0;
        notify(&stage, done)?;
        for (rel, refs) in &self.outputs {
            let (i, name) = refs.first().ok_or_else(|| refuse(rel))?;
            let src = &self.sources[*i];
            let dst = child(&stage, rel);
            let dir = dst.parent().ok_or_else(|| refuse(rel))?;
            receipt::check_path(&dir)?;
            if identity(&stage)? != stage_id || identity(&parent)? != self.parent {
                return Err(refuse("staging directory replaced"));
            }
            if src.tree[name].digest.is_none() {
                fs::create_dir(native(&dst)?)?;
                continue;
            }
            let from = child(&VfsPath::from_raw(&src.root), name);
            receipt::check_path(&from)?;
            let mut prefix = None;
            if let Some(p) = &old {
                let part = child(p, rel);
                let path = native(&part)?;
                if path.try_exists()? {
                    receipt::check_path(&part)?;
                    prefix = Some(path);
                }
            }
            reused += copy_stream(&native(&from)?, &native(&dst)?, prefix.as_deref(), |n| {
                done += n;
                notify(&stage, done)
            })?;
        }
        let tree = snapshot(&stage)?;
        self.check_output(&tree)?;
        if identity(&stage)? != stage_id {
            return Err(refuse("staging directory replaced"));
        }
        let proof = Created::capture(stage, tree)?;
        self.refresh()?;
        let created = proof.publish(target)?;
        self.verify()?;
        Ok((created, reused))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn dedup_rechecks_every_source_and_recovers() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let a = root.join("A");
        let b = root.join("B");
        let dst = root.join("合并");
        let inputs = [
            a.to_string_lossy().to_string(),
            b.to_string_lossy().to_string(),
        ];
        for dir in [&a, &b] {
            fs::create_dir(dir)?;
            fs::write(dir.join("demo"), b"old")?;
        }
        let target = dst.to_string_lossy();
        let original = plan(&target, &inputs)?;
        assert_eq!(original.bytes, 3);
        let second = b.join("demo");
        let m = fs::metadata(&second)?.modified()?;
        fs::write(&second, b"NEW")?;
        File::options().write(true).open(&second)?.set_modified(m)?;
        assert!(
            matches!(original.execute(None,|_,_|Ok(())).await,Err(OpsError::Unsafe(s)) if s.contains("preview again"))
        );
        assert!(!dst.exists());
        fs::write(a.join("data"), vec![17; 2_000_000])?;
        fs::write(a.join("Foo.txt"), b"test")?;
        fs::write(b.join("foo.txt"), b"test")?;
        let next = plan(&target, &inputs)?;
        let mut checkpoint = String::new();
        assert!(matches!(
            next.execute(None, |p, n| {
                checkpoint = p.to_string();
                if n > 1000 {
                    return Err(OpsError::Cancelled);
                }
                Ok(())
            })
            .await,
            Err(OpsError::Cancelled)
        ));
        assert!(!dst.exists());
        let (_, resumed) = next.execute(Some(&checkpoint), |_, _| Ok(())).await?;
        assert!(resumed >= 1_048_576);
        assert_eq!(fs::read(dst.join("demo"))?, b"old");
        assert_eq!(fs::read(dst.join("demo (2)"))?, b"NEW");
        assert!(dst.join("foo (2).txt").is_file());
        next.verify()?;
        assert!(next.execute(None, |_, _| Ok(())).await.is_err());
        fs::write(dst.join("demo"), b"bad")?;
        assert!(next.verify().is_err());
        Ok(())
    }
    #[test]
    fn audit_never_credits_hardlinks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let a = dir.path().join("A");
        let b = dir.path().join("B");
        fs::create_dir(&a)?;
        fs::create_dir(&b)?;
        fs::write(a.join("one"), b"abc")?;
        fs::hard_link(a.join("one"), b.join("one"))?;
        let source = index(&a.to_string_lossy())?;
        let other = index(&b.to_string_lossy())?;
        assert_eq!(source.audit(&other)?["/one"], "no independent copy");
        fs::write(b.join("one"), b"xyz")?;
        assert_eq!(source.audit(&other)?["/one"], "stale");
        assert!(!legal("CON.txt"));
        Ok(())
    }
}
