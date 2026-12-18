//! OS-agnostic virtual filesystem path representation.
//!
//! Handles local paths (Windows drive roots and POSIX roots), UNC shares, WSL namespaces,
//! archive virtual paths, and network schemes without leaking platform separators into `core-*`.

use std::fmt;

/// Logical VFS namespace scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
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
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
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

        // Archive virtual path (e.g. "archive:///Users/alice/demo.zip!/src/main.rs")
        if let Some(rest) = normalized.strip_prefix("archive://") {
            let (archive_part, inner_part) = if let Some(idx) = rest.find("!/") {
                (&rest[..idx], &rest[idx + 2..])
            } else if let Some(stripped_bang) = rest.strip_suffix('!') {
                (stripped_bang, "")
            } else {
                (rest, "")
            };
            let host = Self::from_raw(archive_part);
            let segments = inner_part
                .split('/')
                .filter(|s| !s.is_empty() && *s != ".")
                .map(str::to_owned)
                .collect();
            return Self {
                scheme: VfsScheme::Archive,
                root: format!("archive://{}!", host.as_canonical_string()),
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

    /// Creates a virtual archive root path for browsing inside an archive file as a folder.
    pub fn archive_root(archive_file: &Self) -> Self {
        Self {
            scheme: VfsScheme::Archive,
            root: format!("archive://{}!", archive_file.as_canonical_string()),
            segments: Vec::new(),
        }
    }

    /// Returns `true` when `name` has a supported browsable archive extension.
    pub fn is_supported_archive_name(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        lower.ends_with(".zip")
            || lower.ends_with(".jar")
            || lower.ends_with(".whl")
            || lower.ends_with(".epub")
            || lower.ends_with(".tar")
            || lower.ends_with(".tgz")
            || lower.ends_with(".tar.gz")
            || lower.ends_with(".7z")
            || lower.ends_with(".rar")
            || lower.ends_with(".iso")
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

    pub fn is_archive(&self) -> bool {
        self.scheme == VfsScheme::Archive
    }

    /// For an archive VFS path, returns the underlying host archive file path.
    pub fn archive_host_path(&self) -> Option<Self> {
        if self.scheme != VfsScheme::Archive {
            return None;
        }
        let raw = self
            .root
            .strip_prefix("archive://")?
            .strip_suffix('!')
            .unwrap_or(&self.root);
        Some(Self::from_raw(raw))
    }

    /// For an archive VFS path, returns the inner forward-slash relative path (`""` at archive root).
    pub fn archive_inner_path(&self) -> Option<String> {
        if self.scheme != VfsScheme::Archive {
            return None;
        }
        Some(self.segments.join("/"))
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
        if !self.segments.is_empty() {
            let mut parent = self.clone();
            parent.segments.pop();
            return Some(parent);
        }
        if self.scheme == VfsScheme::Archive {
            return self.archive_host_path().and_then(|host| host.parent());
        }
        None
    }

    /// Returns the terminal segment name, or the root label if at root.
    pub fn file_name(&self) -> &str {
        if let Some(last) = self.segments.last() {
            return last.as_str();
        }
        if self.scheme == VfsScheme::Archive {
            if let Some(trimmed) = self
                .root
                .strip_prefix("archive://")
                .and_then(|s| s.strip_suffix('!'))
            {
                if let Some(name) = trimmed.rsplit('/').next() {
                    if !name.is_empty() {
                        return name;
                    }
                }
            }
        }
        if self.root.is_empty() {
            "/"
        } else {
            &self.root
        }
    }

    /// Returns `(label, path)` breadcrumb pairs from root to this path.
    pub fn breadcrumbs(&self) -> Vec<(String, Self)> {
        if self.scheme == VfsScheme::Archive {
            if let Some(host) = self.archive_host_path() {
                let mut out = host.parent().map(|p| p.breadcrumbs()).unwrap_or_default();
                out.push((host.file_name().to_owned(), Self::archive_root(&host)));
                for idx in 0..self.segments.len() {
                    out.push((
                        self.segments[idx].clone(),
                        Self {
                            scheme: VfsScheme::Archive,
                            root: self.root.clone(),
                            segments: self.segments[..=idx].to_vec(),
                        },
                    ));
                }
                return out;
            }
        }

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
        if self.scheme == VfsScheme::Archive {
            return if self.segments.is_empty() {
                self.root.clone()
            } else {
                format!("{}/{}", self.root, self.segments.join("/"))
            };
        }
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
        if self.scheme == VfsScheme::Virtual || self.scheme == VfsScheme::Archive {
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

    #[test]
    fn archive_paths_support_breadcrumbs_join_and_parent_exit() {
        let host = VfsPath::from_raw("/Users/alice/Downloads/release.zip");
        let root = VfsPath::archive_root(&host);
        assert!(root.is_archive());
        assert_eq!(root.file_name(), "release.zip");
        assert_eq!(root.archive_host_path(), Some(host.clone()));
        assert_eq!(root.archive_inner_path(), Some(String::new()));
        assert_eq!(
            root.parent().map(|p| p.as_canonical_string()),
            Some("/Users/alice/Downloads".to_owned())
        );

        let nested = root.join("src").join("main.rs");
        assert_eq!(
            nested.as_canonical_string(),
            "archive:///Users/alice/Downloads/release.zip!/src/main.rs"
        );
        let parsed = VfsPath::from_raw(&nested.as_canonical_string());
        assert_eq!(parsed, nested);
        assert_eq!(parsed.archive_inner_path(), Some("src/main.rs".to_owned()));
        assert_eq!(parsed.parent(), Some(root.join("src")));

        let crumbs = nested.breadcrumbs();
        assert_eq!(crumbs.last().map(|c| c.0.as_str()), Some("main.rs"));
        assert!(crumbs.iter().any(|c| c.0 == "release.zip" && c.1 == root));
        assert!(crumbs.iter().any(|c| c.0 == "Downloads"));
    }
}
