//! Offline source manifests and copy-only, non-overwriting consolidation.
use super::{
    receipt::{self, identity, native, snapshot, Manifest},
    Created, OpsError, VfsPath,
};
use core_model::FileId;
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

/// Stage of a read-only scan, for progress UI.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScanStage {
    Source,
    Target,
    Plan,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScanProgress {
    pub stage: ScanStage,
    pub entries: usize,
    pub path: String,
}

/// Per-source-file outcome of a read-only content comparison.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CompareCategory {
    /// Same relative path, same bytes, a different file identity.
    SamePath,
    /// Same bytes at a different (renamed or moved) relative path.
    Relocated,
    /// A target entry exists at the same relative path but its bytes differ.
    Different,
    /// No same-path entry and no independent file with the same bytes.
    Missing,
    /// The comparison could not prove an independent copy.
    Unknown,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UnknownReason {
    SameIdentity,
    TargetNotFile,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CompareEntry {
    /// Relative path inside the source root (`BTreeMap` order, therefore deterministic).
    pub path: String,
    pub category: CompareCategory,
    /// Chosen evidence: the same relative path when one exists, otherwise the first
    /// independent content match in relative-path order.
    pub target: Option<String>,
    /// Other independent content matches (relative to the target root), deterministic
    /// and capped at eight. `other_match_count` is the true total.
    pub other_matches: Vec<String>,
    pub other_match_count: usize,
    pub unknown: Option<UnknownReason>,
    /// True when a same-path or content match reused the source file's own file identity
    /// (a hard link). Such an entry never counts as a second copy.
    pub same_identity: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct CompareCounts {
    pub total: usize,
    pub same: usize,
    pub relocated: usize,
    pub different: usize,
    pub missing: usize,
    pub unknown: usize,
}

impl CompareCounts {
    pub fn matched(&self) -> usize {
        self.same.saturating_add(self.relocated)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SharedTarget {
    pub target: String,
    pub sources: Vec<String>,
}

/// Structured result of [`compare_observed`]. A failed scan is an error, never an empty
/// report: callers must not interpret an unsuccessful comparison as zero omissions.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CompareReport {
    pub source_root: String,
    pub target_root: String,
    pub entries: Vec<CompareEntry>,
    pub counts: CompareCounts,
    /// Target paths referenced by more than one source content match. A shared target is
    /// not an independent backup for every source.
    pub shared_targets: Vec<SharedTarget>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PlanConflictKind {
    Identical,
    Case,
    Different,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PlanConflictDetail {
    pub kind: PlanConflictKind,
    pub source: String,
    pub output: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanOutputDetail {
    pub output: String,
    pub is_dir: bool,
    /// `(source inventory index, relative path inside that source)`.
    pub sources: Vec<(usize, String)>,
}

/// Plan plus the structured facts the review UI needs (without parsing CLI strings).
#[derive(Debug, PartialEq)]
pub struct PlanPreview {
    pub plan: Plan,
    pub outputs: Vec<PlanOutputDetail>,
    pub conflicts: Vec<PlanConflictDetail>,
    pub file_count: usize,
    pub dir_count: usize,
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

fn validate_roots(source: &str, target: &str) -> Result<()> {
    let source = VfsPath::from_raw(source);
    let target = VfsPath::from_raw(target);
    for root in [&source, &target] {
        if root.is_virtual() || root.is_archive() {
            return Err(refuse("only two local directories can be compared"));
        }
        receipt::check_path(root)?;
        if !fs::symlink_metadata(native(root)?)?.is_dir() {
            return Err(refuse("only two local directories can be compared"));
        }
    }
    let source_id = identity(&source)?;
    let target_id = identity(&target)?;
    if source_id == target_id {
        return Err(refuse("source and target must be different directories"));
    }
    let mut cursor = Some(target.clone());
    while let Some(dir) = cursor {
        if identity(&dir)? == source_id {
            return Err(refuse("source and target must not contain each other"));
        }
        cursor = dir.parent();
    }
    let mut cursor = Some(source.clone());
    while let Some(dir) = cursor {
        if identity(&dir)? == target_id {
            return Err(refuse("source and target must not contain each other"));
        }
        cursor = dir.parent();
    }
    Ok(())
}

fn index_observed(
    root: &str,
    stage: ScanStage,
    progress: &mut impl FnMut(ScanProgress),
    cancelled: &mut impl FnMut() -> bool,
) -> Result<Inventory> {
    let path = VfsPath::from_raw(root);
    let mut entries = 0usize;
    let mut on_entry = |rel: &str| {
        entries = entries.saturating_add(1);
        progress(ScanProgress {
            stage,
            entries,
            path: rel.to_owned(),
        });
    };
    let tree = receipt::scan_observed(&path, None, true, &mut on_entry, cancelled)?;
    if !tree.get("").is_some_and(|n| n.digest.is_none()) {
        return Err(refuse("select a directory"));
    }
    Ok(Inventory {
        root: path.to_string(),
        tree,
    })
}

fn other_evidence(
    digest_list: &[&str],
    exclude: Option<&str>,
    target: &Inventory,
    source_id: FileId,
) -> (Vec<String>, usize) {
    let mut list = Vec::new();
    let mut count = 0usize;
    for candidate in digest_list.iter().copied() {
        if Some(candidate) == exclude {
            continue;
        }
        if target
            .tree
            .get(candidate)
            .is_some_and(|node| node.id != source_id)
        {
            if list.len() < 8 {
                list.push(candidate.to_owned());
            }
            count = count.saturating_add(1);
        }
    }
    (list, count)
}

fn compare_inventories(source: &Inventory, target: &Inventory) -> CompareReport {
    let mut by_digest: BTreeMap<[u8; 32], Vec<&str>> = BTreeMap::new();
    let mut by_lower: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (rel, node) in &target.tree {
        if rel.is_empty() {
            continue;
        }
        if let Some(digest) = node.digest {
            by_digest.entry(digest).or_default().push(rel.as_str());
        }
        by_lower
            .entry(rel.to_lowercase())
            .or_default()
            .push(rel.as_str());
    }

    let mut entries = Vec::new();
    let mut counts = CompareCounts::default();
    let mut usage: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (rel, node) in &source.tree {
        let Some(digest) = node.digest else {
            continue;
        };
        let digest_list = by_digest.get(&digest).map(Vec::as_slice).unwrap_or(&[]);
        let same_list = by_lower
            .get(&rel.to_lowercase())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        // Prefer the exact spelling, otherwise the first case-insensitive match. Windows
        // file names are case-insensitive and the merge plan already collides on lowercase.
        let same_path = same_list
            .iter()
            .copied()
            .find(|p| *p == rel.as_str())
            .or_else(|| same_list.first().copied());

        let mut category = CompareCategory::Missing;
        let mut chosen: Option<String> = None;
        let mut unknown = None;
        let mut same_identity = false;
        let mut others = Vec::new();
        let mut other_count = 0usize;

        if let Some(same) = same_path {
            chosen = Some(same.to_owned());
            if let Some(same_node) = target.tree.get(same) {
                if same_node.digest.is_none() {
                    category = CompareCategory::Unknown;
                    unknown = Some(UnknownReason::TargetNotFile);
                    let (list, count) = other_evidence(digest_list, Some(same), target, node.id);
                    others = list;
                    other_count = count;
                } else if same_node.digest == Some(digest) {
                    if same_node.id == node.id {
                        same_identity = true;
                        let (list, count) =
                            other_evidence(digest_list, Some(same), target, node.id);
                        if let Some(first) = list.first() {
                            category = CompareCategory::Relocated;
                            chosen = Some(first.clone());
                            others = list[1..].to_vec();
                            other_count = count.saturating_sub(1);
                        } else {
                            category = CompareCategory::Unknown;
                            unknown = Some(UnknownReason::SameIdentity);
                        }
                    } else {
                        category = CompareCategory::SamePath;
                        let (list, count) =
                            other_evidence(digest_list, Some(same), target, node.id);
                        others = list;
                        other_count = count;
                    }
                } else {
                    category = CompareCategory::Different;
                    let (list, count) = other_evidence(digest_list, Some(same), target, node.id);
                    others = list;
                    other_count = count;
                }
            }
        } else {
            let (list, count) = other_evidence(digest_list, None, target, node.id);
            if let Some(first) = list.first() {
                category = CompareCategory::Relocated;
                chosen = Some(first.clone());
                others = list[1..].to_vec();
                other_count = count.saturating_sub(1);
            } else if let Some(link) = digest_list.iter().copied().find(|candidate| {
                target
                    .tree
                    .get(*candidate)
                    .is_some_and(|entry| entry.id == node.id)
            }) {
                same_identity = true;
                category = CompareCategory::Unknown;
                unknown = Some(UnknownReason::SameIdentity);
                chosen = Some(link.to_owned());
            }
        }

        match category {
            CompareCategory::SamePath => counts.same += 1,
            CompareCategory::Relocated => counts.relocated += 1,
            CompareCategory::Different => counts.different += 1,
            CompareCategory::Missing => counts.missing += 1,
            CompareCategory::Unknown => counts.unknown += 1,
        }
        counts.total += 1;
        if matches!(
            category,
            CompareCategory::SamePath | CompareCategory::Relocated
        ) {
            if let Some(chosen) = &chosen {
                usage.entry(chosen.clone()).or_default().push(rel.clone());
            }
        }
        for other in &others {
            usage.entry(other.clone()).or_default().push(rel.clone());
        }
        entries.push(CompareEntry {
            path: rel.clone(),
            category,
            target: chosen,
            other_matches: others,
            other_match_count: other_count,
            unknown,
            same_identity,
        });
    }
    let shared_targets = usage
        .into_iter()
        .filter(|(_, sources)| sources.len() > 1)
        .map(|(target, sources)| SharedTarget { target, sources })
        .collect();
    CompareReport {
        source_root: source.root.clone(),
        target_root: target.root.clone(),
        entries,
        counts,
        shared_targets,
    }
}

/// Read-only content comparison. Neither root is modified. A failed or cancelled scan is an
/// error; callers must display the comparison as incomplete rather than as zero omissions.
pub fn compare_observed(
    source_root: &str,
    target_root: &str,
    mut progress: impl FnMut(ScanProgress),
    mut cancelled: impl FnMut() -> bool,
) -> Result<CompareReport> {
    validate_roots(source_root, target_root)?;
    if cancelled() {
        return Err(OpsError::Cancelled);
    }
    let source = index_observed(
        source_root,
        ScanStage::Source,
        &mut progress,
        &mut cancelled,
    )?;
    let target = index_observed(
        target_root,
        ScanStage::Target,
        &mut progress,
        &mut cancelled,
    )?;
    // Directory identity and containment can change during a long scan.
    validate_roots(source_root, target_root)?;
    Ok(compare_inventories(&source, &target))
}

pub fn compare(source_root: &str, target_root: &str) -> Result<CompareReport> {
    compare_observed(source_root, target_root, |_| {}, || false)
}

pub fn plan(target: &str, roots: &[String]) -> Result<Plan> {
    plan_work(target, roots, &mut |_| {}, &mut || false).map(|preview| preview.plan)
}

pub fn plan_observed(
    target: &str,
    roots: &[String],
    mut progress: impl FnMut(ScanProgress),
    mut cancelled: impl FnMut() -> bool,
) -> Result<PlanPreview> {
    plan_work(target, roots, &mut progress, &mut cancelled)
}

fn plan_work(
    target: &str,
    roots: &[String],
    progress: &mut impl FnMut(ScanProgress),
    cancelled: &mut impl FnMut() -> bool,
) -> Result<PlanPreview> {
    if cancelled() {
        return Err(OpsError::Cancelled);
    }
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
    let mut conflicts = Vec::new();
    let mut taken: BTreeMap<String, (String, Option<[u8; 32]>)> = BTreeMap::new();
    for (i, root) in roots.iter().enumerate() {
        receipt::check_destination(&VfsPath::from_raw(root), &parent)?;
        let inv = index_observed(root, ScanStage::Plan, progress, cancelled)?;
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
                        result.conflicts.push(format!("identical: {rel}"));
                        conflicts.push(PlanConflictDetail {
                            kind: PlanConflictKind::Identical,
                            source: rel.clone(),
                            output: out.clone(),
                        });
                    }
                    break;
                }
                serial += 1;
                let reason = if existing != &out {
                    "case"
                } else {
                    "different"
                };
                let kind = if existing != &out {
                    PlanConflictKind::Case
                } else {
                    PlanConflictKind::Different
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
                conflicts.push(PlanConflictDetail {
                    kind,
                    source: rel.clone(),
                    output: out.clone(),
                });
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
    let mut outputs = Vec::with_capacity(result.outputs.len());
    let mut file_count = 0usize;
    let mut dir_count = 0usize;
    for (output, refs) in &result.outputs {
        let is_dir = refs
            .first()
            .and_then(|(index, rel)| result.sources.get(*index)?.tree.get(rel))
            .is_some_and(|node| node.digest.is_none());
        if is_dir {
            dir_count += 1;
        } else {
            file_count += 1;
        }
        outputs.push(PlanOutputDetail {
            output: output.clone(),
            is_dir,
            sources: refs.clone(),
        });
    }
    Ok(PlanPreview {
        plan: result,
        outputs,
        conflicts,
        file_count,
        dir_count,
    })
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

    fn put(root: &Path, rel: &str, bytes: &[u8]) -> Result<()> {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, bytes)?;
        Ok(())
    }

    fn regular_files(root: &Path) -> Result<usize> {
        let mut stack = vec![root.to_path_buf()];
        let mut count = 0usize;
        while let Some(dir) = stack.pop() {
            for entry in fs::read_dir(&dir)? {
                let entry = entry?;
                if entry.file_type()?.is_dir() {
                    stack.push(entry.path());
                } else {
                    count += 1;
                }
            }
        }
        Ok(count)
    }

    #[tokio::test]
    async fn thousand_file_compare_and_plan_brief() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let left = tmp.path().join("左");
        let right = tmp.path().join("右");
        let dst = tmp.path().join("合并输出");
        fs::create_dir_all(&left)?;
        fs::create_dir_all(&right)?;
        for i in 0..600usize {
            let bytes = format!("S{i:018}");
            assert_eq!(bytes.len(), 19);
            let rel = format!("same/f{i:04}.bin");
            put(&left, &rel, bytes.as_bytes())?;
            put(&right, &rel, bytes.as_bytes())?;
        }
        for i in 0..380usize {
            let bytes = format!("R{i:018}");
            assert_eq!(bytes.len(), 19);
            put(&left, &format!("orig/o{i:04}.bin"), bytes.as_bytes())?;
            put(
                &right,
                &format!("moved/renamed-{i:04}.dat"),
                bytes.as_bytes(),
            )?;
        }
        for i in 0..10usize {
            put(
                &left,
                &format!("conflict/c{i}.bin"),
                format!("D{i:018}").as_bytes(),
            )?;
            put(
                &right,
                &format!("conflict/c{i}.bin"),
                format!("E{i:018}").as_bytes(),
            )?;
        }
        for i in 0..10usize {
            put(
                &left,
                &format!("missing/m{i}.bin"),
                format!("M{i:018}").as_bytes(),
            )?;
        }
        for i in 0..10usize {
            put(
                &right,
                &format!("extra/x{i}.bin"),
                format!("X{i:018}").as_bytes(),
            )?;
        }
        assert_eq!(regular_files(&left)?, 1000);
        assert_eq!(regular_files(&right)?, 1000);

        let left_s = left.to_string_lossy().to_string();
        let right_s = right.to_string_lossy().to_string();
        let report = compare(&left_s, &right_s)?;
        assert_eq!(
            report.counts,
            CompareCounts {
                total: 1000,
                same: 600,
                relocated: 380,
                different: 10,
                missing: 10,
                unknown: 0
            }
        );
        assert_eq!(report.counts.matched(), 980);
        assert!(report.shared_targets.is_empty());
        let relocated = report
            .entries
            .iter()
            .find(|entry| entry.path == "/orig/o0000.bin")
            .ok_or_else(|| OpsError::Unsafe("relocated sample missing".into()))?;
        assert_eq!(relocated.category, CompareCategory::Relocated);
        assert_eq!(relocated.target.as_deref(), Some("/moved/renamed-0000.dat"));
        let different = report
            .entries
            .iter()
            .find(|entry| entry.path == "/conflict/c0.bin")
            .ok_or_else(|| OpsError::Unsafe("different sample missing".into()))?;
        assert_eq!(different.category, CompareCategory::Different);
        assert_eq!(different.target.as_deref(), Some("/conflict/c0.bin"));

        let roots = vec![left_s.clone(), right_s.clone()];
        let preview = plan_observed(&dst.to_string_lossy(), &roots, |_| {}, || false)?;
        assert_eq!(preview.file_count, 1400);
        assert_eq!(preview.dir_count, 6);
        assert_eq!(preview.plan.outputs.len(), 1406);
        assert_eq!(preview.plan.bytes, 1400 * 19);
        assert_eq!(
            preview
                .conflicts
                .iter()
                .filter(|note| note.kind == PlanConflictKind::Identical)
                .count(),
            600
        );
        assert_eq!(
            preview
                .conflicts
                .iter()
                .filter(|note| note.kind == PlanConflictKind::Different)
                .count(),
            10
        );

        let journal = crate::UndoJournal::open(&tmp.path().join("undo.redb"))?;
        journal.merge(&preview.plan, None, |_, _| Ok(())).await?;
        preview.plan.verify()?;
        assert_eq!(regular_files(&dst)?, 1400);
        assert_eq!(regular_files(&left)?, 1000);
        assert_eq!(regular_files(&right)?, 1000);
        assert_eq!(compare(&left_s, &right_s)?, report);
        Ok(())
    }

    #[test]
    fn compare_hardlinks_never_count_as_a_second_copy() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let left = tmp.path().join("left");
        let right = tmp.path().join("right");
        fs::create_dir_all(&left)?;
        fs::create_dir_all(&right)?;
        put(&left, "one.txt", b"AAAA")?;
        fs::hard_link(left.join("one.txt"), right.join("one.txt"))?;
        let left_s = left.to_string_lossy().to_string();
        let right_s = right.to_string_lossy().to_string();
        let report = compare(&left_s, &right_s)?;
        assert_eq!(report.counts.total, 1);
        assert_eq!(report.counts.same, 0);
        assert_eq!(report.counts.unknown, 1);
        let entry = report
            .entries
            .first()
            .ok_or_else(|| OpsError::Unsafe("no entry".into()))?;
        assert_eq!(entry.category, CompareCategory::Unknown);
        assert_eq!(entry.unknown, Some(UnknownReason::SameIdentity));
        assert!(entry.same_identity);

        // A same-path conflict stays a conflict even when the original bytes also exist
        // elsewhere in the target.
        fs::remove_file(right.join("one.txt"))?;
        put(&right, "one.txt", b"BBBB")?;
        put(&right, "elsewhere/copy.bin", b"AAAA")?;
        let report = compare(&left_s, &right_s)?;
        let entry = report
            .entries
            .first()
            .ok_or_else(|| OpsError::Unsafe("no entry".into()))?;
        assert_eq!(entry.category, CompareCategory::Different);
        assert_eq!(entry.target.as_deref(), Some("/one.txt"));
        assert_eq!(entry.other_matches, vec!["/elsewhere/copy.bin".to_string()]);
        assert_eq!(report.counts.different, 1);
        assert_eq!(report.counts.relocated, 0);
        Ok(())
    }

    #[test]
    fn compare_unicode_case_and_shared_target() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let left = tmp.path().join("left");
        let right = tmp.path().join("right");
        fs::create_dir_all(&left)?;
        fs::create_dir_all(&right)?;
        put(&left, "中文/笔记.TXT", b"case-same")?;
        put(&right, "中文/笔记.txt", b"case-same")?;
        put(&left, "字😀.txt", b"emoji")?;
        put(&right, "重命名/字😀.txt", b"emoji")?;
        put(&left, "p1", b"shared")?;
        put(&left, "p2", b"shared")?;
        put(&right, "q", b"shared")?;
        let report = compare(&left.to_string_lossy(), &right.to_string_lossy())?;
        let case = report
            .entries
            .iter()
            .find(|entry| entry.path == "/中文/笔记.TXT")
            .ok_or_else(|| OpsError::Unsafe("case entry missing".into()))?;
        assert_eq!(case.category, CompareCategory::SamePath);
        assert_eq!(case.target.as_deref(), Some("/中文/笔记.txt"));
        let emoji = report
            .entries
            .iter()
            .find(|entry| entry.path == "/字😀.txt")
            .ok_or_else(|| OpsError::Unsafe("emoji entry missing".into()))?;
        assert_eq!(emoji.category, CompareCategory::Relocated);
        assert_eq!(emoji.target.as_deref(), Some("/重命名/字😀.txt"));
        assert_eq!(report.counts.same, 1);
        assert_eq!(report.counts.relocated, 3);
        let shared = report
            .shared_targets
            .iter()
            .find(|item| item.target == "/q")
            .ok_or_else(|| OpsError::Unsafe("shared target missing".into()))?;
        assert_eq!(shared.sources, vec!["/p1".to_string(), "/p2".to_string()]);
        Ok(())
    }

    #[test]
    fn compare_rejects_nested_same_missing_and_symlink_roots() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let left = tmp.path().join("left");
        let right = tmp.path().join("right");
        fs::create_dir_all(left.join("sub"))?;
        fs::create_dir_all(&right)?;
        put(&left, "file.bin", b"x")?;
        let left_s = left.to_string_lossy().to_string();
        let right_s = right.to_string_lossy().to_string();
        let sub_s = left.join("sub").to_string_lossy().to_string();
        assert!(compare(&left_s, &left_s).is_err());
        assert!(compare(&left_s, &sub_s).is_err());
        assert!(compare(&sub_s, &left_s).is_err());
        assert!(compare(&left_s, &tmp.path().join("missing").to_string_lossy()).is_err());
        assert!(matches!(
            compare_observed(&left_s, &right_s, |_| {}, || true),
            Err(OpsError::Cancelled)
        ));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(left.join("file.bin"), left.join("link.bin"))?;
            assert!(compare(&left_s, &right_s).is_err());
        }
        Ok(())
    }

    #[tokio::test]
    async fn changed_source_and_cancelled_merge_never_report_success() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let left = tmp.path().join("left");
        let right = tmp.path().join("right");
        fs::create_dir_all(&left)?;
        fs::create_dir_all(&right)?;
        put(&left, "big.bin", &vec![7u8; 4000])?;
        put(&right, "other.bin", &vec![9u8; 4000])?;
        let roots = vec![
            left.to_string_lossy().to_string(),
            right.to_string_lossy().to_string(),
        ];
        let dst = tmp.path().join("changed-output");
        let preview = plan_observed(&dst.to_string_lossy(), &roots, |_| {}, || false)?;
        put(&left, "big.bin", &vec![8u8; 4000])?;
        let journal = crate::UndoJournal::open(&tmp.path().join("undo.redb"))?;
        assert!(journal
            .merge(&preview.plan, None, |_, _| Ok(()))
            .await
            .is_err());
        assert!(!dst.exists());

        let dst_cancel = tmp.path().join("cancelled-output");
        let preview = plan_observed(&dst_cancel.to_string_lossy(), &roots, |_| {}, || false)?;
        assert!(matches!(
            journal
                .merge(&preview.plan, None, |_, n| {
                    if n > 0 {
                        Err(OpsError::Cancelled)
                    } else {
                        Ok(())
                    }
                })
                .await,
            Err(OpsError::Cancelled)
        ));
        assert!(!dst_cancel.exists());
        assert_eq!(regular_files(&left)?, 1);
        assert_eq!(regular_files(&right)?, 1);
        Ok(())
    }
}
