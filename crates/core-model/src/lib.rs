#![forbid(unsafe_code)]

//! Pure, OS-agnostic domain types for FolioTrail.
//!
//! Hard invariant: ZERO OS dependencies (`windows`, `std::fs`, `tokio` are strictly forbidden).

pub mod path;
pub mod snapshot;

pub use path::{VfsPath, VfsScheme};
pub use snapshot::{
    natural_cmp, ArenaSlice, CloudStatus, DirectorySnapshot, DirectorySnapshotBuilder, EntryFlags,
    EntryKind, EntryView, FileId, FilterSpec, SnapshotEntryInput, SortDirection, SortKey, SortSpec,
    StringArena,
};
