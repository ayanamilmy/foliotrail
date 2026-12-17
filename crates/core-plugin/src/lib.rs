#![forbid(unsafe_code)]

//! Capability-scoped single-file plugin sandbox host contract.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PluginError {
    #[error("capability denied: {0}")]
    CapabilityDenied(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PluginCapability {
    ReadMetadata,
    CustomColumn,
    PreviewRenderer,
}
