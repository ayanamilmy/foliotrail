#![forbid(unsafe_code)]

//! Cancellable viewport-prioritized thumbnail & MotW-safe preview pipeline contract.

use core_model::FileId;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("unsupported media format")]
    UnsupportedFormat,
    #[error("corrupt or truncated media input: {0}")]
    CorruptInput(String),
    #[error("decode cancelled")]
    Cancelled,
}

/// Cache key invariant: `(FileId / PathHash, Size, Mtime, TargetDim)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThumbnailCacheKey {
    pub file_id: FileId,
    pub size_bytes: u64,
    pub modified_ns: i64,
    pub target_dim: u32,
}

/// Safe header sniffer for memory-safe preview dispatching (never panics on corrupt/truncated bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetectedMediaKind {
    Png,
    Jpeg,
    Pdf,
    Psd,
    Zip,
    Unknown,
}

/// Inspects raw bytes without panicking or allocating unbounded memory.
pub fn sniff_media_header(bytes: &[u8]) -> Result<DetectedMediaKind, MediaError> {
    if bytes.is_empty() {
        return Err(MediaError::CorruptInput("empty file".to_string()));
    }
    if bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        return Ok(DetectedMediaKind::Png);
    }
    if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
        return Ok(DetectedMediaKind::Jpeg);
    }
    if bytes.len() >= 5 && &bytes[..5] == b"%PDF-" {
        return Ok(DetectedMediaKind::Pdf);
    }
    if bytes.len() >= 4 && &bytes[..4] == b"8BPS" {
        return Ok(DetectedMediaKind::Psd);
    }
    if bytes.len() >= 4 && bytes[..4] == [b'P', b'K', 0x03, 0x04] {
        return Ok(DetectedMediaKind::Zip);
    }
    Ok(DetectedMediaKind::Unknown)
}

mod imagekit;
pub use imagekit::{dib_to_bmp, normalize_image, NormalizedImage};
mod raster;
pub use raster::{thumbnail, Thumbnail};
