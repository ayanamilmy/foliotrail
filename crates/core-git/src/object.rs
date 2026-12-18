//! Read-only reader for Git loose and packed objects. This intentionally never writes into a
//! repository, never executes hooks, and never invokes an external git executable.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use flate2::read::ZlibDecoder;

use crate::sha1::sha1_hex;
use crate::GitError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitObjectKind {
    Commit,
    Tree,
    Blob,
    Tag,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitObject {
    pub kind: GitObjectKind,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GitTreeEntry {
    pub mode: u32,
    pub name: String,
    pub oid: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitModeKind {
    Blob,
    Executable,
    Symlink,
    Tree,
    Submodule,
}

pub(crate) fn tree_entry_kind(mode: u32) -> GitModeKind {
    if mode == 0o040000 {
        GitModeKind::Tree
    } else if mode == 0o120000 {
        GitModeKind::Symlink
    } else if mode == 0o160000 {
        GitModeKind::Submodule
    } else if mode & 0o111 != 0 {
        GitModeKind::Executable
    } else {
        GitModeKind::Blob
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitCommit {
    pub id: String,
    pub tree: String,
    pub parents: Vec<String>,
    pub summary: String,
    pub message: String,
    pub author_name: String,
    pub author_email: String,
    pub authored_ms: i64,
    pub committed_ms: i64,
}

#[derive(Debug, Clone)]
struct PackFile {
    oids: Vec<[u8; 20]>,
    offsets: Vec<u64>,
    offset_index: HashMap<u64, usize>,
    pack_path: PathBuf,
}

impl PackFile {
    fn find(&self, oid: &[u8; 20]) -> Option<usize> {
        self.oids.binary_search(oid).ok()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ObjectStore {
    objects_dir: PathBuf,
    packs: Vec<PackFile>,
    cache: HashMap<String, GitObject>,
}

impl ObjectStore {
    pub(crate) fn open(objects_dir: &Path) -> Result<Self, GitError> {
        let mut packs = Vec::new();
        let pack_dir = objects_dir.join("pack");
        if let Ok(entries) = fs::read_dir(&pack_dir) {
            let mut idx_paths: Vec<PathBuf> = entries
                .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                .filter(|path| path.extension().is_some_and(|ext| ext == "idx"))
                .collect();
            idx_paths.sort();
            for idx_path in idx_paths {
                let pack_path = idx_path.with_extension("pack");
                if pack_path.is_file() {
                    packs.push(parse_pack_index(&idx_path, &pack_path)?);
                }
            }
        }
        Ok(Self {
            objects_dir: objects_dir.to_path_buf(),
            packs,
            cache: HashMap::new(),
        })
    }

    pub(crate) fn read_object(&mut self, oid: &str) -> Result<GitObject, GitError> {
        self.read_object_depth(oid, 0)
    }

    fn read_object_depth(&mut self, oid: &str, depth: usize) -> Result<GitObject, GitError> {
        if depth > 64 {
            return Err(GitError::Corrupt("pack delta chain is too deep".into()));
        }
        let key = oid.to_ascii_lowercase();
        if let Some(object) = self.cache.get(&key) {
            return Ok(object.clone());
        }
        let raw = hex_to_oid(&key)?;
        if let Some(object) = self.read_loose(&key)? {
            self.cache.insert(key, object.clone());
            return Ok(object);
        }
        let mut found = None;
        for (index, pack) in self.packs.iter().enumerate() {
            if pack.find(&raw).is_some() {
                found = Some(index);
                break;
            }
        }
        let Some(pack_index) = found else {
            return Err(GitError::Corrupt(format!(
                "Git object {oid} is missing from loose and packed storage"
            )));
        };
        let offset = self.packs[pack_index]
            .find(&raw)
            .and_then(|entry| self.packs[pack_index].offsets.get(entry).copied())
            .ok_or_else(|| GitError::Corrupt(format!("pack index has no offset for {oid}")))?;
        let object = self.read_pack_object(pack_index, offset, depth)?;
        self.cache.insert(key, object.clone());
        Ok(object)
    }

    fn read_loose(&self, oid: &str) -> Result<Option<GitObject>, GitError> {
        let path = self.objects_dir.join(&oid[..2]).join(&oid[2..]);
        if !path.is_file() {
            return Ok(None);
        }
        let compressed = fs::read(path)?;
        let mut decoder = ZlibDecoder::new(compressed.as_slice());
        let mut inflated = Vec::new();
        decoder.read_to_end(&mut inflated)?;
        if sha1_hex(&inflated) != oid {
            return Err(GitError::Corrupt(format!(
                "loose Git object {oid} failed its SHA-1 integrity check"
            )));
        }
        let nul = inflated
            .iter()
            .position(|byte| *byte == 0)
            .ok_or_else(|| GitError::Corrupt("loose Git object has no header terminator".into()))?;
        let header = std::str::from_utf8(&inflated[..nul])
            .map_err(|_| GitError::Corrupt("loose Git object header is not UTF-8".into()))?;
        let (kind_text, size_text) = header
            .split_once(' ')
            .ok_or_else(|| GitError::Corrupt("loose Git object header is malformed".into()))?;
        let kind = match kind_text {
            "commit" => GitObjectKind::Commit,
            "tree" => GitObjectKind::Tree,
            "blob" => GitObjectKind::Blob,
            "tag" => GitObjectKind::Tag,
            other => return Err(GitError::Unsupported(format!("Git object type {other}"))),
        };
        let expected: usize = size_text
            .parse()
            .map_err(|_| GitError::Corrupt("loose Git object size is invalid".into()))?;
        let data = &inflated[nul + 1..];
        if data.len() != expected {
            return Err(GitError::Corrupt(format!(
                "loose Git object {oid} declared {expected} bytes but has {}",
                data.len()
            )));
        }
        Ok(Some(GitObject {
            kind,
            data: data.to_vec(),
        }))
    }

    fn read_pack_object(
        &mut self,
        pack_index: usize,
        offset: u64,
        depth: usize,
    ) -> Result<GitObject, GitError> {
        let pack_path = self.packs[pack_index].pack_path.clone();
        let mut file = File::open(&pack_path)?;
        file.seek(SeekFrom::Start(offset))?;
        let mut reader = BufReader::new(file);
        let mut first = [0u8; 1];
        reader.read_exact(&mut first)?;
        let object_type = (first[0] >> 4) & 0x07;
        let mut declared_size = u64::from(first[0] & 0x0f);
        let mut shift = 4u32;
        let mut byte = first[0];
        while byte & 0x80 != 0 {
            reader.read_exact(&mut first)?;
            byte = first[0];
            declared_size |= u64::from(byte & 0x7f) << shift;
            shift = shift.saturating_add(7);
            if shift > 63 {
                return Err(GitError::Corrupt("pack object size overflows".into()));
            }
        }
        let mut base_oid: Option<String> = None;
        let kind = match object_type {
            1 => GitObjectKind::Commit,
            2 => GitObjectKind::Tree,
            3 => GitObjectKind::Blob,
            4 => GitObjectKind::Tag,
            6 => {
                let mut c = [0u8; 1];
                reader.read_exact(&mut c)?;
                let mut distance = u64::from(c[0] & 0x7f);
                while c[0] & 0x80 != 0 {
                    reader.read_exact(&mut c)?;
                    distance = distance
                        .checked_add(1)
                        .and_then(|value| value.checked_shl(7))
                        .map(|value| value | u64::from(c[0] & 0x7f))
                        .ok_or_else(|| GitError::Corrupt("OFS_DELTA distance overflow".into()))?;
                }
                let base_offset = offset.checked_sub(distance).ok_or_else(|| {
                    GitError::Corrupt("OFS_DELTA points before pack start".into())
                })?;
                let base_index = self.packs[pack_index]
                    .offset_index
                    .get(&base_offset)
                    .copied()
                    .ok_or_else(|| GitError::Corrupt("OFS_DELTA base is not indexed".into()))?;
                base_oid = Some(oid_to_hex(&self.packs[pack_index].oids[base_index]));
                GitObjectKind::Blob
            }
            7 => {
                let mut base = [0u8; 20];
                reader.read_exact(&mut base)?;
                base_oid = Some(oid_to_hex(&base));
                GitObjectKind::Blob
            }
            other => {
                return Err(GitError::Corrupt(format!(
                    "pack object has invalid type {other}"
                )))
            }
        };
        let mut decoder = ZlibDecoder::new(reader);
        let mut data = Vec::new();
        decoder.read_to_end(&mut data)?;
        if data.len() as u64 != declared_size {
            return Err(GitError::Corrupt(format!(
                "pack object at {offset} declared {declared_size} bytes but inflated to {}",
                data.len()
            )));
        }
        let Some(base_oid) = base_oid else {
            return Ok(GitObject { kind, data });
        };
        let base = self.read_object_depth(&base_oid, depth + 1)?;
        let resolved = apply_delta(&base.data, &data)?;
        Ok(GitObject {
            kind: base.kind,
            data: resolved,
        })
    }
}

fn parse_pack_index(idx_path: &Path, pack_path: &Path) -> Result<PackFile, GitError> {
    let bytes = fs::read(idx_path)?;
    if bytes.len() < 8 + 1024 + 40 {
        return Err(GitError::Corrupt(format!(
            "pack index is too short: {}",
            idx_path.display()
        )));
    }
    if &bytes[..4] != b"\xfftOc" {
        return Err(GitError::Unsupported(
            "pack index version 1 is not supported (only v2)".into(),
        ));
    }
    let version = be_u32(&bytes[4..8]);
    if version != 2 {
        return Err(GitError::Unsupported(format!(
            "pack index version {version} is not supported"
        )));
    }
    let count = be_u32(&bytes[8 + 255 * 4..8 + 256 * 4]) as usize;
    let oids_start = 8 + 1024;
    let crc_start = oids_start + count * 20;
    let offsets_start = crc_start + count * 4;
    let large_start = offsets_start + count * 4;
    let trailer_start = bytes.len() - 40;
    if large_start > trailer_start {
        return Err(GitError::Corrupt("pack index tables are truncated".into()));
    }
    let mut oids = Vec::with_capacity(count);
    for index in 0..count {
        let start = oids_start + index * 20;
        let oid: [u8; 20] = bytes[start..start + 20]
            .try_into()
            .map_err(|_| GitError::Corrupt("pack index oid slice is invalid".into()))?;
        oids.push(oid);
    }
    let mut offsets = Vec::with_capacity(count);
    let mut offset_index = HashMap::with_capacity(count);
    for index in 0..count {
        let raw = be_u32(&bytes[offsets_start + index * 4..]);
        let offset = if raw & 0x8000_0000 == 0 {
            u64::from(raw)
        } else {
            let large_index = (raw & 0x7fff_ffff) as usize;
            let start = large_start + large_index * 8;
            if start + 8 > trailer_start {
                return Err(GitError::Corrupt(
                    "pack index large offset is out of bounds".into(),
                ));
            }
            be_u64(&bytes[start..start + 8])
        };
        offsets.push(offset);
        offset_index.insert(offset, index);
    }
    Ok(PackFile {
        oids,
        offsets,
        offset_index,
        pack_path: pack_path.to_path_buf(),
    })
}

fn be_u32(bytes: &[u8]) -> u32 {
    let mut raw = [0u8; 4];
    raw.copy_from_slice(&bytes[..4]);
    u32::from_be_bytes(raw)
}

fn be_u64(bytes: &[u8]) -> u64 {
    let mut raw = [0u8; 8];
    raw.copy_from_slice(&bytes[..8]);
    u64::from_be_bytes(raw)
}

pub(crate) fn oid_to_hex(oid: &[u8; 20]) -> String {
    let mut out = String::with_capacity(40);
    for byte in oid {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub(crate) fn hex_to_oid(hex: &str) -> Result<[u8; 20], GitError> {
    if hex.len() != 40 || !hex.is_ascii() {
        return Err(GitError::Corrupt(format!(
            "Git object id is not 40 hexadecimal characters: {hex}"
        )));
    }
    let mut out = [0u8; 20];
    let bytes = hex.as_bytes();
    for (index, slot) in out.iter_mut().enumerate() {
        let high = hex_nibble(bytes[index * 2])?;
        let low = hex_nibble(bytes[index * 2 + 1])?;
        *slot = high << 4 | low;
    }
    Ok(out)
}

fn hex_nibble(byte: u8) -> Result<u8, GitError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(GitError::Corrupt("Git object id contains non-hex".into())),
    }
}

fn apply_delta(base: &[u8], delta: &[u8]) -> Result<Vec<u8>, GitError> {
    let mut cursor = 0usize;
    let source_size = delta_varint(delta, &mut cursor)?;
    let target_size = delta_varint(delta, &mut cursor)?;
    if source_size != base.len() {
        return Err(GitError::Corrupt(format!(
            "pack delta expects base size {source_size} but got {}",
            base.len()
        )));
    }
    let mut out = Vec::with_capacity(target_size);
    while cursor < delta.len() {
        let op = delta[cursor];
        cursor += 1;
        if op & 0x80 != 0 {
            let mut offset = 0usize;
            let mut size = 0usize;
            for bit in 0..4 {
                if op & (1 << bit) != 0 {
                    offset |= usize::from(take_delta_byte(delta, &mut cursor)?) << (bit * 8);
                }
            }
            for bit in 0..3 {
                if op & (0x10 << bit) != 0 {
                    size |= usize::from(take_delta_byte(delta, &mut cursor)?) << (bit * 8);
                }
            }
            if size == 0 {
                size = 0x10000;
            }
            let end = offset
                .checked_add(size)
                .ok_or_else(|| GitError::Corrupt("delta copy range overflow".into()))?;
            let slice = base
                .get(offset..end)
                .ok_or_else(|| GitError::Corrupt("delta copies outside its base".into()))?;
            out.extend_from_slice(slice);
        } else if op != 0 {
            let size = usize::from(op);
            let end = cursor
                .checked_add(size)
                .ok_or_else(|| GitError::Corrupt("delta insert range overflow".into()))?;
            let slice = delta
                .get(cursor..end)
                .ok_or_else(|| GitError::Corrupt("delta insert runs past its data".into()))?;
            out.extend_from_slice(slice);
            cursor = end;
        } else {
            return Err(GitError::Corrupt("pack delta has reserved opcode 0".into()));
        }
    }
    if out.len() != target_size {
        return Err(GitError::Corrupt(format!(
            "pack delta produced {} bytes, expected {target_size}",
            out.len()
        )));
    }
    Ok(out)
}

fn take_delta_byte(delta: &[u8], cursor: &mut usize) -> Result<u8, GitError> {
    let byte = delta
        .get(*cursor)
        .copied()
        .ok_or_else(|| GitError::Corrupt("pack delta ended in an opcode".into()))?;
    *cursor += 1;
    Ok(byte)
}

fn delta_varint(delta: &[u8], cursor: &mut usize) -> Result<usize, GitError> {
    let mut value = 0usize;
    let mut shift = 0u32;
    loop {
        let byte = take_delta_byte(delta, cursor)?;
        value |= usize::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
        shift += 7;
        if shift > 63 {
            return Err(GitError::Corrupt("pack delta size varint overflows".into()));
        }
    }
}

pub(crate) fn parse_tree(data: &[u8]) -> Result<Vec<GitTreeEntry>, GitError> {
    let mut entries = Vec::new();
    let mut cursor = 0usize;
    while cursor < data.len() {
        let space = data[cursor..]
            .iter()
            .position(|byte| *byte == b' ')
            .ok_or_else(|| GitError::Corrupt("tree entry has no mode separator".into()))?
            + cursor;
        let mode_text = std::str::from_utf8(&data[cursor..space])
            .map_err(|_| GitError::Corrupt("tree mode is not ASCII".into()))?;
        let mode = u32::from_str_radix(mode_text, 8)
            .map_err(|_| GitError::Corrupt(format!("tree mode is invalid: {mode_text}")))?;
        let nul = data[space + 1..]
            .iter()
            .position(|byte| *byte == 0)
            .ok_or_else(|| GitError::Corrupt("tree entry name has no terminator".into()))?
            + space
            + 1;
        let name = String::from_utf8_lossy(&data[space + 1..nul]).into_owned();
        let oid_start = nul + 1;
        if oid_start + 20 > data.len() {
            return Err(GitError::Corrupt("tree entry oid is truncated".into()));
        }
        let oid: [u8; 20] = data[oid_start..oid_start + 20]
            .try_into()
            .map_err(|_| GitError::Corrupt("tree entry oid slice is invalid".into()))?;
        entries.push(GitTreeEntry {
            mode,
            name,
            oid: oid_to_hex(&oid),
        });
        cursor = oid_start + 20;
    }
    Ok(entries)
}

pub(crate) fn parse_commit(oid: &str, data: &[u8]) -> Result<GitCommit, GitError> {
    let text = String::from_utf8_lossy(data);
    let (headers, message) = text
        .split_once("\n\n")
        .map_or((text.as_ref(), ""), |(headers, message)| (headers, message));
    let mut tree = String::new();
    let mut parents = Vec::new();
    let mut author_name = String::new();
    let mut author_email = String::new();
    let mut authored_ms = 0i64;
    let mut committed_ms = 0i64;
    for line in headers.lines() {
        if let Some(value) = line.strip_prefix("tree ") {
            tree = value.trim().to_owned();
        } else if let Some(value) = line.strip_prefix("parent ") {
            parents.push(value.trim().to_owned());
        } else if let Some(value) = line.strip_prefix("author ") {
            let (name, email, time) = parse_ident(value);
            author_name = name;
            author_email = email;
            authored_ms = time;
        } else if let Some(value) = line.strip_prefix("committer ") {
            committed_ms = parse_ident(value).2;
        }
    }
    if tree.len() != 40 {
        return Err(GitError::Corrupt("commit has no valid tree id".into()));
    }
    let summary = message
        .lines()
        .next()
        .map(|line| line.trim().to_owned())
        .unwrap_or_default();
    Ok(GitCommit {
        id: oid.to_owned(),
        tree,
        parents,
        summary,
        message: message.trim_end_matches('\n').to_owned(),
        author_name,
        author_email,
        authored_ms,
        committed_ms,
    })
}

fn parse_ident(value: &str) -> (String, String, i64) {
    let Some(open) = value.rfind('<') else {
        return (value.trim().to_owned(), String::new(), 0);
    };
    let name = value[..open].trim().to_owned();
    let Some(close_rel) = value[open + 1..].find('>') else {
        return (name, String::new(), 0);
    };
    let close = open + 1 + close_rel;
    let email = value[open + 1..close].to_owned();
    let rest = &value[close + 1..];
    let timestamp = rest
        .split_whitespace()
        .next()
        .and_then(|raw| raw.parse::<i64>().ok())
        .unwrap_or(0);
    let milliseconds = timestamp.saturating_mul(1000);
    (name, email, milliseconds)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delta_resolves_copy_and_insert_instructions() {
        let base = b"hello world";
        // base size 11, target size 5, then copy offset 6 length 5.
        let delta = [11u8, 5, 0x80 | 0x01 | 0x10, 6, 5];
        let resolved = apply_delta(base, &delta);
        assert_eq!(resolved.ok().as_deref(), Some(&b"world"[..]));
    }

    #[test]
    fn tree_and_commit_parsers_read_standard_shapes() {
        let mut tree_bytes = b"100644 a.txt\0".to_vec();
        tree_bytes.extend_from_slice(&[0x11; 20]);
        let entries = parse_tree(&tree_bytes).ok();
        let entries = entries.unwrap_or_default();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries.first().map(|entry| entry.name.as_str()),
            Some("a.txt")
        );
        let commit = b"tree 1111111111111111111111111111111111111111\nparent 2222222222222222222222222222222222222222\nauthor Ada <ada@example.invalid> 1700000000 +0000\ncommitter Ada <ada@example.invalid> 1700000001 +0000\n\nsubject line\nbody\n";
        let parsed = parse_commit("3333333333333333333333333333333333333333", commit);
        let parsed = parsed.ok();
        assert_eq!(parsed.as_ref().map(|value| value.parents.len()), Some(1));
        assert_eq!(
            parsed.as_ref().map(|value| value.summary.as_str()),
            Some("subject line")
        );
        assert_eq!(
            parsed.as_ref().map(|value| value.committed_ms),
            Some(1_700_000_001_000)
        );
    }
}
