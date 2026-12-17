//! Data-oriented directory snapshot using a flat UTF-8 `StringArena` + Structure-of-Arrays (SoA)
//! metadata columns + `Vec<u32>` view indices.
//!
//! Designed for the 500k-entry budget: zero per-entry heap strings, <20ms filter/sort for 100k items.

use std::cmp::Ordering;

use bitflags::bitflags;

use crate::VfsPath;

/// OS-agnostic persistent file identifier: `(VolumeSerialNumber, FileId128)` on Windows,
/// `(dev_t, ino_t)` on macOS/POSIX. Used for symlink cycle detection and thumbnail cache keys.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct FileId {
    pub volume: u64,
    pub object_id: u128,
}

impl FileId {
    pub const INVALID: Self = Self {
        volume: 0,
        object_id: 0,
    };

    pub const fn new(volume: u64, object_id: u128) -> Self {
        Self { volume, object_id }
    }

    pub const fn is_valid(self) -> bool {
        self.volume != 0 || self.object_id != 0
    }
}

/// Slice descriptor into a `StringArena`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ArenaSlice {
    pub offset: u32,
    pub len: u32,
}

/// Flat contiguous UTF-8 buffer storing all entry names without per-item heap allocations.
#[derive(Debug, Clone, Default)]
pub struct StringArena {
    bytes: Vec<u8>,
}

impl StringArena {
    pub fn with_capacity(byte_cap: usize) -> Self {
        Self {
            bytes: Vec::with_capacity(byte_cap),
        }
    }

    /// Appends a UTF-8 string and returns its `(offset, len)` slice.
    pub fn push(&mut self, s: &str) -> ArenaSlice {
        let offset = u32::try_from(self.bytes.len()).unwrap_or(u32::MAX);
        let len = u32::try_from(s.len()).unwrap_or(0);
        self.bytes.extend_from_slice(s.as_bytes());
        ArenaSlice { offset, len }
    }

    /// Appends the lowercase-folded version of `s` for zero-alloc filtering.
    pub fn push_lowercase(&mut self, s: &str) -> ArenaSlice {
        let offset = u32::try_from(self.bytes.len()).unwrap_or(u32::MAX);
        if s.is_ascii() {
            self.bytes.extend(s.bytes().map(|b| b.to_ascii_lowercase()));
        } else {
            for ch in s.chars() {
                for lower in ch.to_lowercase() {
                    let mut buf = [0u8; 4];
                    let encoded = lower.encode_utf8(&mut buf);
                    self.bytes.extend_from_slice(encoded.as_bytes());
                }
            }
        }
        let end = u32::try_from(self.bytes.len()).unwrap_or(u32::MAX);
        ArenaSlice {
            offset,
            len: end.saturating_sub(offset),
        }
    }

    /// Borrows a previously pushed UTF-8 slice in O(1).
    pub fn get(&self, slice: ArenaSlice) -> &str {
        let start = slice.offset as usize;
        let end = start.saturating_add(slice.len as usize);
        if let Some(raw) = self.bytes.get(start..end) {
            std::str::from_utf8(raw).unwrap_or("")
        } else {
            ""
        }
    }

    pub fn len_bytes(&self) -> usize {
        self.bytes.len()
    }
}

/// High-level filesystem entry classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EntryKind {
    File,
    Directory,
    Symlink,
    Junction,
    Volume,
    Unknown,
}

impl EntryKind {
    pub const fn is_dir_like(self) -> bool {
        matches!(self, Self::Directory | Self::Junction | Self::Volume)
    }
}

/// Cloud placeholder hydration state (Windows CfApi / macOS FileProvider).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum CloudStatus {
    #[default]
    Local,
    Pinned,
    Hydrated,
    Dehydrated,
    Unknown,
}

bitflags! {
    /// Compact filesystem attribute bitmask stored in SoA columns.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
    pub struct EntryFlags: u16 {
        const HIDDEN          = 1 << 0;
        const SYSTEM          = 1 << 1;
        const READ_ONLY       = 1 << 2;
        const ARCHIVE         = 1 << 3;
        const REPARSE_POINT   = 1 << 4;
        const SPARSE          = 1 << 5;
        const COMPRESSED      = 1 << 6;
        const MARK_OF_THE_WEB = 1 << 7;
    }
}

/// Sort column selector.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SortKey {
    #[default]
    Name,
    Size,
    Modified,
    Extension,
}

/// Sort ordering direction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SortDirection {
    #[default]
    Ascending,
    Descending,
}

impl SortDirection {
    pub const fn toggled(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }
}

/// Complete sorting policy for a directory view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortSpec {
    pub key: SortKey,
    pub direction: SortDirection,
    pub folders_first: bool,
}

impl Default for SortSpec {
    fn default() -> Self {
        Self {
            key: SortKey::Name,
            direction: SortDirection::Ascending,
            folders_first: true,
        }
    }
}

/// Filtering policy for a directory view.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilterSpec {
    pub query: String,
    pub show_hidden: bool,
}

/// Lightweight borrowed row view over a single index in a `DirectorySnapshot`.
#[derive(Debug, Clone, Copy)]
pub struct EntryView<'a> {
    pub index: u32,
    pub name: &'a str,
    pub extension: &'a str,
    pub file_id: FileId,
    pub kind: EntryKind,
    pub size: u64,
    pub modified_ns: i64,
    pub created_ns: i64,
    pub flags: EntryFlags,
    pub cloud_status: CloudStatus,
}

/// Immutable Structure-of-Arrays (SoA) directory listing.
#[derive(Debug, Clone)]
pub struct DirectorySnapshot {
    path: VfsPath,
    arena: StringArena,
    names: Vec<ArenaSlice>,
    names_lower: Vec<ArenaSlice>,
    ext_offsets: Vec<u16>,
    file_ids: Vec<FileId>,
    kinds: Vec<EntryKind>,
    sizes: Vec<u64>,
    modified_ns: Vec<i64>,
    created_ns: Vec<i64>,
    flags: Vec<EntryFlags>,
    cloud_status: Vec<CloudStatus>,
}

impl DirectorySnapshot {
    pub fn empty(path: VfsPath) -> Self {
        Self {
            path,
            arena: StringArena::default(),
            names: Vec::new(),
            names_lower: Vec::new(),
            ext_offsets: Vec::new(),
            file_ids: Vec::new(),
            kinds: Vec::new(),
            sizes: Vec::new(),
            modified_ns: Vec::new(),
            created_ns: Vec::new(),
            flags: Vec::new(),
            cloud_status: Vec::new(),
        }
    }

    pub fn path(&self) -> &VfsPath {
        &self.path
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    pub fn arena_bytes(&self) -> usize {
        self.arena.len_bytes()
    }

    pub fn name(&self, idx: u32) -> &str {
        self.names
            .get(idx as usize)
            .map(|&s| self.arena.get(s))
            .unwrap_or("")
    }

    pub fn name_lower(&self, idx: u32) -> &str {
        self.names_lower
            .get(idx as usize)
            .map(|&s| self.arena.get(s))
            .unwrap_or("")
    }

    pub fn extension(&self, idx: u32) -> &str {
        let Some(&offset) = self.ext_offsets.get(idx as usize) else {
            return "";
        };
        if offset == u16::MAX {
            return "";
        }
        let name = self.name(idx);
        name.get(offset as usize..).unwrap_or("")
    }

    pub fn kind(&self, idx: u32) -> EntryKind {
        self.kinds
            .get(idx as usize)
            .copied()
            .unwrap_or(EntryKind::Unknown)
    }

    pub fn size(&self, idx: u32) -> u64 {
        self.sizes.get(idx as usize).copied().unwrap_or(0)
    }

    pub fn modified_ns(&self, idx: u32) -> i64 {
        self.modified_ns.get(idx as usize).copied().unwrap_or(0)
    }

    pub fn flags(&self, idx: u32) -> EntryFlags {
        self.flags
            .get(idx as usize)
            .copied()
            .unwrap_or_else(EntryFlags::empty)
    }

    pub fn cloud_status(&self, idx: u32) -> CloudStatus {
        self.cloud_status
            .get(idx as usize)
            .copied()
            .unwrap_or(CloudStatus::Local)
    }

    pub fn entry(&self, idx: u32) -> Option<EntryView<'_>> {
        let i = idx as usize;
        if i >= self.names.len() {
            return None;
        }
        Some(EntryView {
            index: idx,
            name: self.name(idx),
            extension: self.extension(idx),
            file_id: self.file_ids[i],
            kind: self.kinds[i],
            size: self.sizes[i],
            modified_ns: self.modified_ns[i],
            created_ns: self.created_ns[i],
            flags: self.flags[i],
            cloud_status: self.cloud_status[i],
        })
    }

    /// Computes a filtered & sorted `Vec<u32>` index view without allocating any entry strings.
    ///
    /// Pass an OS-native localized comparator (e.g., `os_win::compare_names_natural`) or `natural_cmp`.
    pub fn compute_view<F>(&self, filter: &FilterSpec, sort: &SortSpec, name_cmp: F) -> Vec<u32>
    where
        F: Fn(&str, &str) -> Ordering,
    {
        let query_lower = filter.query.trim().to_lowercase();
        let has_query = !query_lower.is_empty();

        let mut indices = Vec::with_capacity(self.len());
        for i in 0..self.len() {
            if !filter.show_hidden && self.flags[i].contains(EntryFlags::HIDDEN) {
                continue;
            }
            if has_query {
                let lower = self.arena.get(self.names_lower[i]);
                if !lower.contains(&query_lower) {
                    continue;
                }
            }
            if let Ok(idx) = u32::try_from(i) {
                indices.push(idx);
            }
        }

        indices.sort_unstable_by(|&a, &b| {
            let ia = a as usize;
            let ib = b as usize;

            if sort.folders_first {
                let da = self.kinds[ia].is_dir_like();
                let db = self.kinds[ib].is_dir_like();
                if da != db {
                    return if da {
                        Ordering::Less
                    } else {
                        Ordering::Greater
                    };
                }
            }

            let primary = match sort.key {
                SortKey::Name => {
                    let na = self.arena.get(self.names[ia]);
                    let nb = self.arena.get(self.names[ib]);
                    name_cmp(na, nb)
                }
                SortKey::Size => self.sizes[ia].cmp(&self.sizes[ib]),
                SortKey::Modified => self.modified_ns[ia].cmp(&self.modified_ns[ib]),
                SortKey::Extension => {
                    let ea = self.extension(a);
                    let eb = self.extension(b);
                    name_cmp(ea, eb)
                }
            };

            let ordered = match sort.direction {
                SortDirection::Ascending => primary,
                SortDirection::Descending => primary.reverse(),
            };

            if ordered == Ordering::Equal && sort.key != SortKey::Name {
                let na = self.arena.get(self.names[ia]);
                let nb = self.arena.get(self.names[ib]);
                name_cmp(na, nb)
            } else {
                ordered
            }
        });

        indices
    }
}

/// Builder for constructing a `DirectorySnapshot` with pre-sized SoA columns.
#[derive(Debug)]
pub struct DirectorySnapshotBuilder {
    path: VfsPath,
    arena: StringArena,
    names: Vec<ArenaSlice>,
    names_lower: Vec<ArenaSlice>,
    ext_offsets: Vec<u16>,
    file_ids: Vec<FileId>,
    kinds: Vec<EntryKind>,
    sizes: Vec<u64>,
    modified_ns: Vec<i64>,
    created_ns: Vec<i64>,
    flags: Vec<EntryFlags>,
    cloud_status: Vec<CloudStatus>,
}

/// Input parameters for appending a single entry to `DirectorySnapshotBuilder`.
#[derive(Debug, Clone, Copy)]
pub struct SnapshotEntryInput<'a> {
    pub name: &'a str,
    pub file_id: FileId,
    pub kind: EntryKind,
    pub size: u64,
    pub modified_ns: i64,
    pub created_ns: i64,
    pub flags: EntryFlags,
    pub cloud_status: CloudStatus,
}

impl DirectorySnapshotBuilder {
    pub fn with_capacity(path: VfsPath, estimated_entries: usize) -> Self {
        Self {
            path,
            arena: StringArena::with_capacity(estimated_entries.saturating_mul(48)),
            names: Vec::with_capacity(estimated_entries),
            names_lower: Vec::with_capacity(estimated_entries),
            ext_offsets: Vec::with_capacity(estimated_entries),
            file_ids: Vec::with_capacity(estimated_entries),
            kinds: Vec::with_capacity(estimated_entries),
            sizes: Vec::with_capacity(estimated_entries),
            modified_ns: Vec::with_capacity(estimated_entries),
            created_ns: Vec::with_capacity(estimated_entries),
            flags: Vec::with_capacity(estimated_entries),
            cloud_status: Vec::with_capacity(estimated_entries),
        }
    }

    pub fn push(&mut self, entry: SnapshotEntryInput<'_>) {
        let name_slice = self.arena.push(entry.name);
        let lower_slice = self.arena.push_lowercase(entry.name);
        let ext_offset = if entry.kind.is_dir_like() {
            u16::MAX
        } else {
            compute_extension_offset(entry.name)
        };

        self.names.push(name_slice);
        self.names_lower.push(lower_slice);
        self.ext_offsets.push(ext_offset);
        self.file_ids.push(entry.file_id);
        self.kinds.push(entry.kind);
        self.sizes.push(entry.size);
        self.modified_ns.push(entry.modified_ns);
        self.created_ns.push(entry.created_ns);
        self.flags.push(entry.flags);
        self.cloud_status.push(entry.cloud_status);
    }

    pub fn build(self) -> DirectorySnapshot {
        DirectorySnapshot {
            path: self.path,
            arena: self.arena,
            names: self.names,
            names_lower: self.names_lower,
            ext_offsets: self.ext_offsets,
            file_ids: self.file_ids,
            kinds: self.kinds,
            sizes: self.sizes,
            modified_ns: self.modified_ns,
            created_ns: self.created_ns,
            flags: self.flags,
            cloud_status: self.cloud_status,
        }
    }
}

fn compute_extension_offset(name: &str) -> u16 {
    if let Some(dot) = name.rfind('.') {
        if dot > 0 && dot + 1 < name.len() {
            return u16::try_from(dot + 1).unwrap_or(u16::MAX);
        }
    }
    u16::MAX
}

/// Zero-allocation natural comparator (`item2.txt` < `item10.txt`, ASCII case-insensitive).
///
/// Used as the pure OS-agnostic fallback when no platform localized collator is injected.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let mut i = 0usize;
    let mut j = 0usize;

    while i < ab.len() && j < bb.len() {
        let ca = ab[i];
        let cb = bb[j];
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let start_a = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let start_b = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let num_a = strip_leading_zeros(&ab[start_a..i]);
            let num_b = strip_leading_zeros(&bb[start_b..j]);
            match num_a.len().cmp(&num_b.len()) {
                Ordering::Equal => match num_a.cmp(num_b) {
                    Ordering::Equal => {
                        // Shorter raw digit run (fewer leading zeros) orders first
                        let raw_ord = (i - start_a).cmp(&(j - start_b));
                        if raw_ord != Ordering::Equal {
                            return raw_ord;
                        }
                    }
                    other => return other,
                },
                other => return other,
            }
        } else {
            let la = ca.to_ascii_lowercase();
            let lb = cb.to_ascii_lowercase();
            if la != lb {
                return la.cmp(&lb);
            }
            i += 1;
            j += 1;
        }
    }
    ab.len().cmp(&bb.len())
}

fn strip_leading_zeros(digits: &[u8]) -> &[u8] {
    let mut k = 0;
    while k + 1 < digits.len() && digits[k] == b'0' {
        k += 1;
    }
    &digits[k..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order_sorts_numbers_intuitively() {
        assert_eq!(natural_cmp("file2.txt", "file10.txt"), Ordering::Less);
        assert_eq!(natural_cmp("Photo_1.jpg", "photo_2.jpg"), Ordering::Less);
        assert_eq!(natural_cmp("img001.png", "img1.png"), Ordering::Greater);
    }

    #[test]
    fn snapshot_soa_filters_and_sorts_without_allocating_strings() {
        let mut b = DirectorySnapshotBuilder::with_capacity(VfsPath::from_raw("C:/work"), 4);
        b.push(SnapshotEntryInput {
            name: "report10.pdf",
            file_id: FileId::new(1, 10),
            kind: EntryKind::File,
            size: 500,
            modified_ns: 200,
            created_ns: 100,
            flags: EntryFlags::empty(),
            cloud_status: CloudStatus::Local,
        });
        b.push(SnapshotEntryInput {
            name: "report2.pdf",
            file_id: FileId::new(1, 11),
            kind: EntryKind::File,
            size: 1200,
            modified_ns: 300,
            created_ns: 100,
            flags: EntryFlags::empty(),
            cloud_status: CloudStatus::Local,
        });
        b.push(SnapshotEntryInput {
            name: ".hidden",
            file_id: FileId::new(1, 12),
            kind: EntryKind::File,
            size: 1,
            modified_ns: 10,
            created_ns: 10,
            flags: EntryFlags::HIDDEN,
            cloud_status: CloudStatus::Local,
        });
        b.push(SnapshotEntryInput {
            name: "Assets",
            file_id: FileId::new(1, 13),
            kind: EntryKind::Directory,
            size: 0,
            modified_ns: 50,
            created_ns: 50,
            flags: EntryFlags::empty(),
            cloud_status: CloudStatus::Local,
        });

        let snap = b.build();
        let view = snap.compute_view(&FilterSpec::default(), &SortSpec::default(), natural_cmp);
        assert_eq!(view.len(), 3);
        assert_eq!(snap.name(view[0]), "Assets");
        assert_eq!(snap.name(view[1]), "report2.pdf");
        assert_eq!(snap.name(view[2]), "report10.pdf");
        assert_eq!(snap.extension(view[1]), "pdf");
        assert_eq!(snap.extension(view[0]), "");

        let filtered = snap.compute_view(
            &FilterSpec {
                query: "REPORT".to_owned(),
                show_hidden: false,
            },
            &SortSpec {
                key: SortKey::Size,
                direction: SortDirection::Descending,
                folders_first: true,
            },
            natural_cmp,
        );
        assert_eq!(filtered.len(), 2);
        assert_eq!(snap.name(filtered[0]), "report2.pdf");
        assert_eq!(snap.name(filtered[1]), "report10.pdf");
    }
}
