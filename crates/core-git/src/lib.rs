//! Native, in-process, read-only Git repository reader for FolioTrail.
//!
//! This is the first foundation of hard goal A: an existing Git repository can be inspected
//! without spawning `git.exe`, without placing FolioTrail's own history inside the repository,
//! and without writing its index, refs, objects or working tree. Writes (stage/commit/switch/
//! safe merge) are deliberately not exposed until safe transactions and parity tests exist.

mod ignore;
mod object;
mod repo;
mod sha1;
mod write;

#[cfg(test)]
mod tests;

pub use object::GitCommit;
pub use repo::{
    is_object_id, GitChange, GitChangeKind, GitGraph, GitHead, GitRef, GitStatus, Repository,
};
pub use write::{
    GitBranchOutcome, GitCommitOutcome, GitIdentity, GitStageOutcome, GitSwitchOutcome,
};

#[derive(Debug, thiserror::Error)]
pub enum GitError {
    #[error("not a Git repository: {0}")]
    NotRepository(String),
    #[error("unsupported Git feature: {0}")]
    Unsupported(String),
    #[error("corrupt Git repository: {0}")]
    Corrupt(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}
