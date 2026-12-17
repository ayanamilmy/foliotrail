//! Extended-length Win32 path normalization (`\\?\` and `\\?\UNC\`).
//!
//! Ensures >260 char paths, trailing dots/spaces, and reserved names never crash Win32 APIs.

use core_model::{VfsPath, VfsScheme};

/// Converts an OS-agnostic `VfsPath` into a Windows extended-length path string.
///
/// Examples:
/// - `C:/Users/Alice/file.` -> `\\?\C:\Users\Alice\file.`
/// - `//nas/share/dir` -> `\\?\UNC\nas\share\dir`
/// - `//wsl.localhost/Ubuntu/home` -> `\\?\UNC\wsl.localhost\Ubuntu\home`
pub fn to_extended_win32_path(path: &VfsPath) -> Option<String> {
    if path.is_virtual() {
        return None;
    }

    match path.scheme() {
        VfsScheme::Unc | VfsScheme::Wsl => {
            let root_trimmed = path.root().trim_start_matches('/');
            if root_trimmed.is_empty() {
                return None;
            }
            let mut out = String::from(r"\\?\UNC\");
            out.push_str(&root_trimmed.replace('/', "\\"));
            for seg in path.segments() {
                out.push('\\');
                out.push_str(seg);
            }
            Some(out)
        }
        VfsScheme::Local => {
            let root = path.root();
            if root.len() == 2 && root.as_bytes()[1] == b':' {
                let mut out = String::with_capacity(64);
                out.push_str(r"\\?\");
                out.push_str(root);
                out.push('\\');
                for (i, seg) in path.segments().iter().enumerate() {
                    if i > 0 {
                        out.push('\\');
                    }
                    out.push_str(seg);
                }
                Some(out)
            } else {
                None
            }
        }
        VfsScheme::Archive | VfsScheme::Network | VfsScheme::Virtual => None,
    }
}

/// Encodes a Rust `&str` into a NUL-terminated UTF-16 `Vec<u16>`.
pub fn to_wide_null(s: &str) -> Vec<u16> {
    let mut wide = Vec::with_capacity(s.len().saturating_add(1));
    wide.extend(s.encode_utf16());
    wide.push(0);
    wide
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_long_paths_unc_and_trailing_dots() {
        let local = VfsPath::from_raw("C:/deep/trailing. /file.");
        assert_eq!(
            to_extended_win32_path(&local).as_deref(),
            Some(r"\\?\C:\deep\trailing. \file.")
        );

        let root_only = VfsPath::from_raw("D:/");
        assert_eq!(
            to_extended_win32_path(&root_only).as_deref(),
            Some(r"\\?\D:\")
        );

        let unc = VfsPath::from_raw("//nas/media/4k");
        assert_eq!(
            to_extended_win32_path(&unc).as_deref(),
            Some(r"\\?\UNC\nas\media\4k")
        );

        let wsl = VfsPath::from_raw("//wsl.localhost/Ubuntu/home/dev");
        assert_eq!(
            to_extended_win32_path(&wsl).as_deref(),
            Some(r"\\?\UNC\wsl.localhost\Ubuntu\home\dev")
        );
    }
}
