//! OS-agnostic virtual filesystem path representation.
//!
//! Handles local paths (Windows drive roots and POSIX roots), UNC shares, WSL namespaces,
//! archive virtual paths, and network schemes without leaking platform separators into `core-*`.

use std::fmt;

/// Logical VFS namespace scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VfsScheme {
    Local,
    Unc,
    Wsl,
    Archive,
    Network,
    Virtual,
}

/// Normalized, OS-agnostic path used across all `core-*` crates.
///
/// Internally stores a canonical forward-slash representation (`C:/Users/Alice`,
/// `//server/share/dir`, `//wsl.localhost/Ubuntu/home`, `/Users/alice`).
/// Preserves exact segment names including trailing dots/spaces, CJK, Arabic RTL, and Emoji.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct VfsPath {
    scheme: VfsScheme,
    /// Root prefix, e.g. `"C:"`, `"//server/share"`, `"//wsl.localhost/Ubuntu"`, or `""` for POSIX `/`.
    root: String,
    /// Logical path segments beneath `root`.
    segments: Vec<String>,
}

impl VfsPath {
    /// Parses a user-supplied or OS path string into an OS-agnostic `VfsPath`.
    pub fn from_raw(input: &str) -> Self {
        let stripped = input
            .strip_prefix(r"\\?\UNC\")
            .map(|rest| format!("//{rest}"))
            .or_else(|| input.strip_prefix(r"\\?\").map(str::to_owned))
            .unwrap_or_else(|| input.to_owned());

        let normalized = stripped.replace('\\', "/");

        if let Some(unc_body) = normalized.strip_prefix("//") {
            let mut parts = unc_body.split('/').filter(|s| !s.is_empty());
            let host = parts.next().unwrap_or_default();
            let share = parts.next().unwrap_or_default();
            let scheme = if host.eq_ignore_ascii_case("wsl.localhost")
                || host.eq_ignore_ascii_case("wsl$")
            {
                VfsScheme::Wsl
            } else {
                VfsScheme::Unc
            };
            let root = if share.is_empty() {
                format!("//{host}")
            } else {
                format!("//{host}/{share}")
            };
            let segments = parts.map(str::to_owned).collect();
            return Self {
                scheme,
                root,
                segments,
            };
        }

        // Windows drive-letter root like `C:` or `C:/foo/bar`
        let bytes = normalized.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            let drive = format!("{}:", (bytes[0] as char).to_ascii_uppercase());
            let rest = &normalized[2..];
            let segments = rest
                .split('/')
                .filter(|s| !s.is_empty() && *s != ".")
                .map(str::to_owned)
                .collect();
            return Self {
                scheme: VfsScheme::Local,
                root: drive,
                segments,
            };
        }

        // Virtual root (e.g. "virtual://drives")
        if let Some(rest) = normalized.strip_prefix("virtual://") {
            let segments = rest
                .split('/')
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect();
            return Self {
                scheme: VfsScheme::Virtual,
                root: "virtual://".to_owned(),
                segments,
            };
        }

        // POSIX-style root `/...` or relative
        let segments = normalized
            .split('/')
            .filter(|s| !s.is_empty() && *s != ".")
            .map(str::to_owned)
            .collect();
        Self {
            scheme: VfsScheme::Local,
            root: String::new(),
            segments,
        }
    }

    /// Creates the virtual "This PC / Volumes" root path.
    pub fn volumes_root() -> Self {
        Self {
            scheme: VfsScheme::Virtual,
            root: "virtual://".to_owned(),
            segments: vec!["volumes".to_owned()],
        }
    }

    pub fn scheme(&self) -> VfsScheme {
        self.scheme
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    pub fn segments(&self) -> &[String] {
        &self.segments
    }

    pub fn is_virtual(&self) -> bool {
        self.scheme == VfsScheme::Virtual
    }

    /// Returns a child path by appending a single exact segment (preserving trailing dots/spaces).
    pub fn join(&self, segment: &str) -> Self {
        let mut next = self.clone();
        if !segment.is_empty() && segment != "." {
            next.segments.push(segment.to_owned());
        }
        next
    }

    /// Returns the parent directory path, or `None` if already at root.
    pub fn parent(&self) -> Option<Self> {
        if self.segments.is_empty() {
            return None;
        }
        let mut parent = self.clone();
        parent.segments.pop();
        Some(parent)
    }

    /// Returns the terminal segment name, or the root label if at root.
    pub fn file_name(&self) -> &str {
        self.segments.last().map(String::as_str).unwrap_or_else(|| {
            if self.root.is_empty() {
                "/"
            } else {
                &self.root
            }
        })
    }

    /// Returns `(label, path)` breadcrumb pairs from root to this path.
    pub fn breadcrumbs(&self) -> Vec<(String, Self)> {
        let mut out = Vec::with_capacity(self.segments.len() + 1);
        let root_label = if self.root.is_empty() {
            "/".to_owned()
        } else {
            self.root.clone()
        };
        out.push((
            root_label,
            Self {
                scheme: self.scheme,
                root: self.root.clone(),
                segments: Vec::new(),
            },
        ));
        for idx in 0..self.segments.len() {
            out.push((
                self.segments[idx].clone(),
                Self {
                    scheme: self.scheme,
                    root: self.root.clone(),
                    segments: self.segments[..=idx].to_vec(),
                },
            ));
        }
        out
    }

    /// Canonical forward-slash string representation.
    pub fn as_canonical_string(&self) -> String {
        if self.scheme == VfsScheme::Virtual {
            return format!("{}{}", self.root, self.segments.join("/"));
        }
        if self.root.is_empty() {
            if self.segments.is_empty() {
                "/".to_owned()
            } else {
                format!("/{}", self.segments.join("/"))
            }
        } else if self.segments.is_empty() {
            format!("{}/", self.root)
        } else {
            format!("{}/{}", self.root, self.segments.join("/"))
        }
    }

    /// Formats a native-looking display path for Windows (`\`) or POSIX (`/`).
    pub fn to_platform_display(&self, use_backslash: bool) -> String {
        let canonical = self.as_canonical_string();
        if self.scheme == VfsScheme::Virtual {
            return canonical;
        }
        if use_backslash {
            canonical.replace('/', "\\")
        } else {
            canonical
        }
    }
}

impl fmt::Display for VfsPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_canonical_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_windows_long_and_unc_and_wsl_paths() {
        let win = VfsPath::from_raw(r"\\?\C:\Users\测试\dir \file.");
        assert_eq!(win.scheme(), VfsScheme::Local);
        assert_eq!(win.root(), "C:");
        assert_eq!(win.segments(), &["Users", "测试", "dir ", "file."]);
        assert_eq!(win.file_name(), "file.");

        let unc = VfsPath::from_raw(r"\\?\UNC\nas01\media\photos");
        assert_eq!(unc.scheme(), VfsScheme::Unc);
        assert_eq!(unc.root(), "//nas01/media");
        assert_eq!(unc.segments(), &["photos"]);

        let wsl = VfsPath::from_raw(r"\\wsl.localhost\Ubuntu-24.04\home\dev");
        assert_eq!(wsl.scheme(), VfsScheme::Wsl);
        assert_eq!(wsl.root(), "//wsl.localhost/Ubuntu-24.04");
        assert_eq!(wsl.segments(), &["home", "dev"]);
    }

    #[test]
    fn preserves_posix_paths_and_breadcrumbs() {
        let mac = VfsPath::from_raw("/Users/alice/Documents/报告📄");
        assert_eq!(mac.scheme(), VfsScheme::Local);
        assert_eq!(mac.root(), "");
        assert_eq!(mac.as_canonical_string(), "/Users/alice/Documents/报告📄");

        let crumbs = mac.breadcrumbs();
        assert_eq!(crumbs.len(), 5);
        assert_eq!(crumbs[0].0, "/");
        assert_eq!(crumbs[4].0, "报告📄");
        assert_eq!(
            mac.parent().map(|p| p.file_name().to_owned()),
            Some("Documents".to_owned())
        );
    }
}
