//! Git-compatible ignore evaluation for untracked status.
//!
//! The registry was unreachable and no Rust `ignore` crate was cached, so this is a conservative
//! in-repo implementation of the documented gitignore rules: nested `.gitignore`, negation,
//! directory patterns, `**`, `.git/info/exclude`, and `core.excludesFile`. Any unreadable,
//! non-UTF-8 or unsupported include directive returns an error before callers may stage untracked
//! files. Tracked index entries are never filtered by these rules.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::GitError;

#[derive(Debug, Clone)]
struct Pattern {
    base: String,
    negated: bool,
    anchored: bool,
    dir_only: bool,
    text: String,
    segments: Vec<String>,
}

impl Pattern {
    fn parse(raw: &str, base: &str) -> Option<Self> {
        let trimmed = trim_trailing_spaces(raw);
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return None;
        }
        let mut text: &str = trimmed.as_str();
        let mut negated = false;
        if let Some(rest) = text.strip_prefix('!') {
            negated = true;
            text = rest;
        }
        if text.is_empty() {
            return None;
        }
        let mut dir_only = false;
        if text.ends_with('/') && !is_escaped_at_end(text, text.len() - 1) {
            dir_only = true;
            text = &text[..text.len() - 1];
        }
        let mut anchored = false;
        if let Some(rest) = text.strip_prefix('/') {
            anchored = true;
            text = rest;
        }
        if text.is_empty() {
            return None;
        }
        let segments = split_unescaped_slash(text);
        anchored = anchored || segments.len() > 1;
        Some(Self {
            base: base.to_owned(),
            negated,
            anchored,
            dir_only,
            text: text.to_owned(),
            segments,
        })
    }

    fn matches(&self, path: &str, is_dir: bool) -> bool {
        if self.dir_only && !is_dir {
            return false;
        }
        let relative = if self.base.is_empty() {
            path
        } else if let Some(rest) = path.strip_prefix(self.base.as_str()) {
            let Some(rest) = rest.strip_prefix('/') else {
                return false;
            };
            rest
        } else {
            return false;
        };
        if self.anchored {
            let path_segments: Vec<&str> = relative.split('/').collect();
            segments_match(&self.segments, &path_segments)
        } else {
            let Some(name) = relative.rsplit('/').next() else {
                return false;
            };
            glob_match(&self.text, name)
        }
    }
}

fn is_escaped_at_end(text: &str, index: usize) -> bool {
    let bytes = text.as_bytes();
    let mut backslashes = 0usize;
    let mut cursor = index;
    while cursor > 0 && bytes[cursor - 1] == b'\\' {
        backslashes += 1;
        cursor -= 1;
    }
    backslashes % 2 == 1
}

fn trim_trailing_spaces(raw: &str) -> String {
    let mut chars: Vec<char> = raw.chars().collect();
    while chars.last() == Some(&' ') {
        let index = chars.len() - 1;
        let mut backslashes = 0usize;
        let mut cursor = index;
        while cursor > 0 && chars[cursor - 1] == '\\' {
            backslashes += 1;
            cursor -= 1;
        }
        if backslashes % 2 == 1 {
            break;
        }
        chars.pop();
    }
    chars.into_iter().collect()
}

fn split_unescaped_slash(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut escaped = false;
    for ch in text.chars() {
        if escaped {
            current.push('\\');
            current.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '/' {
            out.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    if escaped {
        current.push('\\');
    }
    out.push(current);
    out
}

fn segments_match(pattern: &[String], path: &[&str]) -> bool {
    let pattern_len = pattern.len();
    let path_len = path.len();
    let mut dp = vec![vec![false; path_len + 1]; pattern_len + 1];
    dp[pattern_len][path_len] = true;
    for pattern_index in (0..pattern_len).rev() {
        let segment = &pattern[pattern_index];
        if segment == "**" {
            for path_index in (0..=path_len).rev() {
                dp[pattern_index][path_index] = dp[pattern_index + 1][path_index]
                    || (path_index < path_len && dp[pattern_index][path_index + 1]);
            }
            // A trailing `/**` only matches entries inside the directory, not the directory
            // itself. The recurrence above would also accept an empty remainder.
            if pattern_index + 1 == pattern_len {
                for path_index in 0..=path_len {
                    dp[pattern_index][path_index] =
                        path_index < path_len && dp[pattern_index][path_index + 1];
                }
            }
        } else {
            for path_index in 0..path_len {
                dp[pattern_index][path_index] =
                    glob_match(segment, path[path_index]) && dp[pattern_index + 1][path_index + 1];
            }
        }
    }
    dp[0][0]
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let mut memo = vec![vec![None; text.len() + 1]; pattern.len() + 1];
    fn go(
        pattern: &[char],
        text: &[char],
        pattern_index: usize,
        text_index: usize,
        memo: &mut [Vec<Option<bool>>],
    ) -> bool {
        if pattern_index == pattern.len() {
            return text_index == text.len();
        }
        if let Some(result) = memo[pattern_index][text_index] {
            return result;
        }
        let result = match pattern[pattern_index] {
            '*' => {
                let mut next = pattern_index + 1;
                while next < pattern.len() && pattern[next] == '*' {
                    next += 1;
                }
                go(pattern, text, next, text_index, memo)
                    || (text_index < text.len()
                        && go(pattern, text, pattern_index, text_index + 1, memo))
            }
            '?' => {
                text_index < text.len()
                    && go(pattern, text, pattern_index + 1, text_index + 1, memo)
            }
            '\\' => {
                let literal = if pattern_index + 1 < pattern.len() {
                    pattern[pattern_index + 1]
                } else {
                    '\\'
                };
                let next = (pattern_index + 2).min(pattern.len());
                text_index < text.len()
                    && text[text_index] == literal
                    && go(pattern, text, next, text_index + 1, memo)
            }
            '[' => {
                if let Some((matched, next)) =
                    class_match(pattern, pattern_index + 1, text.get(text_index).copied())
                {
                    matched && go(pattern, text, next, text_index + 1, memo)
                } else {
                    text.get(text_index) == Some(&'[')
                        && go(pattern, text, pattern_index + 1, text_index + 1, memo)
                }
            }
            literal => {
                text.get(text_index) == Some(&literal)
                    && go(pattern, text, pattern_index + 1, text_index + 1, memo)
            }
        };
        memo[pattern_index][text_index] = Some(result);
        result
    }
    go(&pattern, &text, 0, 0, &mut memo)
}

fn class_match(pattern: &[char], start: usize, candidate: Option<char>) -> Option<(bool, usize)> {
    let mut index = start;
    let mut negated = false;
    if matches!(pattern.get(index), Some('!') | Some('^')) {
        negated = true;
        index += 1;
    }
    let mut matched = false;
    let mut first = true;
    while index < pattern.len() {
        if pattern[index] == ']' && !first {
            return Some((matched != negated, index + 1));
        }
        first = false;
        let (low, next) = read_class_char(pattern, index);
        index = next;
        if pattern.get(index) == Some(&'-') && pattern.get(index + 1).is_some_and(|ch| *ch != ']') {
            let (high, next) = read_class_char(pattern, index + 1);
            index = next;
            if let Some(ch) = candidate {
                if low <= ch && ch <= high {
                    matched = true;
                }
            }
        } else if candidate == Some(low) {
            matched = true;
        }
    }
    None
}

fn read_class_char(pattern: &[char], index: usize) -> (char, usize) {
    if pattern.get(index) == Some(&'\\') && index + 1 < pattern.len() {
        (pattern[index + 1], index + 2)
    } else {
        (pattern[index], index + 1)
    }
}

fn read_patterns(path: &Path, base: &str, fold: bool) -> Result<Vec<Pattern>, GitError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => {
            return Err(GitError::Unsupported(format!(
                "cannot read ignore rules {}: {err}",
                path.display()
            )))
        }
    };
    let text = String::from_utf8(bytes).map_err(|_| {
        GitError::Unsupported(format!(
            "ignore file is not valid UTF-8: {}",
            path.display()
        ))
    })?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let mut patterns = Vec::new();
    let mut text = text.to_owned();
    if fold {
        text.make_ascii_lowercase();
    }
    for line in text.lines() {
        if let Some(pattern) = Pattern::parse(line, base) {
            patterns.push(pattern);
        }
    }
    Ok(patterns)
}

fn config_value(line: &str) -> &str {
    let mut quoted = false;
    let mut escaped = false;
    for (index, ch) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            quoted = !quoted;
        } else if !quoted && (ch == '#' || ch == ';') {
            return line[..index].trim();
        }
    }
    line.trim()
}

fn unquote_value(raw: &str) -> String {
    let raw = raw.trim();
    let inner = raw
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(raw);
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn configured_excludes(config_files: &[PathBuf]) -> Result<(Option<PathBuf>, bool), GitError> {
    let mut fold = false;
    let mut selected: Option<PathBuf> = None;
    for path in config_files {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(err) => {
                return Err(GitError::Unsupported(format!(
                    "cannot read Git config {}: {err}",
                    path.display()
                )))
            }
        };
        let text = String::from_utf8(bytes).map_err(|_| {
            GitError::Unsupported(format!("Git config is not valid UTF-8: {}", path.display()))
        })?;
        let mut in_core = false;
        for raw_line in text.lines() {
            let line = config_value(raw_line);
            if line.is_empty() {
                continue;
            }
            if line.starts_with('[') {
                let section = line.trim_end_matches(']').trim_start_matches('[').trim();
                let section_name = section.split_whitespace().next().unwrap_or(section);
                if section_name.eq_ignore_ascii_case("include")
                    || section_name.eq_ignore_ascii_case("includeif")
                {
                    return Err(GitError::Unsupported(
                        "Git config includes are not supported for ignore evaluation; refusing untracked staging".into(),
                    ));
                }
                in_core = section_name.eq_ignore_ascii_case("core");
                continue;
            }
            if !in_core {
                continue;
            }
            if line.eq_ignore_ascii_case("ignorecase") {
                fold = true;
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            if key.trim().eq_ignore_ascii_case("ignorecase") {
                fold = match unquote_value(value).to_ascii_lowercase().as_str() {
                    "true" | "yes" | "on" | "1" => true,
                    "false" | "no" | "off" | "0" | "" => false,
                    _ => return Err(GitError::Unsupported("invalid core.ignoreCase".into())),
                };
            }
            if key.trim().eq_ignore_ascii_case("excludesfile") {
                let value = unquote_value(value);
                if value.is_empty() {
                    selected = None;
                } else {
                    let raw = PathBuf::from(&value);
                    let expanded = if let Some(rest) = value.strip_prefix("~/") {
                        std::env::var_os("HOME")
                            .or_else(|| std::env::var_os("USERPROFILE"))
                            .map(|home| PathBuf::from(home).join(rest))
                            .unwrap_or(raw)
                    } else {
                        raw
                    };
                    selected = Some(expanded);
                }
            }
        }
    }
    Ok((selected, fold))
}

/// Default Git config locations (no files are read here; only used by normal app discovery).
pub(crate) fn default_global_configs() -> Vec<PathBuf> {
    if let Some(explicit) = std::env::var_os("GIT_CONFIG_GLOBAL") {
        if !explicit.is_empty() {
            return vec![PathBuf::from(explicit)];
        }
    }
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let mut out = Vec::new();
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME") {
        out.push(PathBuf::from(xdg).join("git").join("config"));
    } else if let Some(home) = &home {
        out.push(
            PathBuf::from(home)
                .join(".config")
                .join("git")
                .join("config"),
        );
    }
    if let Some(home) = home {
        let legacy = PathBuf::from(home).join(".gitconfig");
        if !out.contains(&legacy) {
            out.push(legacy);
        }
    }
    out
}

fn is_ignored(layers: &[Vec<Pattern>], path: &str, is_dir: bool) -> bool {
    let mut ignored = false;
    for patterns in layers {
        for pattern in patterns {
            if pattern.matches(path, is_dir) {
                ignored = !pattern.negated;
            }
        }
    }
    ignored
}

fn match_path(path: &str, fold: bool) -> std::borrow::Cow<'_, str> {
    if fold {
        std::borrow::Cow::Owned(path.to_ascii_lowercase())
    } else {
        std::borrow::Cow::Borrowed(path)
    }
}

fn walk(
    dir: &Path,
    prefix: &str,
    tracked: &BTreeSet<String>,
    layers: &mut Vec<Vec<Pattern>>,
    out: &mut Vec<String>,
    fold: bool,
) -> Result<(), GitError> {
    let ignore_path = dir.join(".gitignore");
    let patterns = read_patterns(&ignore_path, &match_path(prefix, fold), fold)?;
    let had_patterns = !patterns.is_empty();
    if had_patterns {
        layers.push(patterns);
    }
    let result = (|| -> Result<(), GitError> {
        let entries = fs::read_dir(dir)?;
        for entry in entries {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.eq_ignore_ascii_case(".git") {
                continue;
            }
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let file_type = entry.file_type()?;
            let is_dir = file_type.is_dir();
            if is_dir {
                if is_ignored(layers, &match_path(&path, fold), true) {
                    continue;
                }
                walk(&entry.path(), &path, tracked, layers, out, fold)?;
            } else if !tracked.contains(&path)
                && !is_ignored(layers, &match_path(&path, fold), false)
            {
                out.push(path);
            }
        }
        Ok(())
    })();
    if had_patterns {
        layers.pop();
    }
    result
}

pub(crate) fn collect_untracked(
    work_tree: &Path,
    git_dir: &Path,
    common_dir: &Path,
    global_configs: &[PathBuf],
    tracked: &BTreeSet<String>,
) -> Result<Vec<String>, GitError> {
    let mut layers = Vec::new();
    let mut config_files = global_configs.to_vec();
    let local_config = common_dir.join("config");
    if !config_files.contains(&local_config) {
        config_files.push(local_config);
    }
    let (explicit, fold) = configured_excludes(&config_files)?;
    // An XDG global ignore file applies even if the sibling config does not exist.
    let fallback = global_configs
        .iter()
        .find(|p| p.ends_with("git/config"))
        .map(|p| p.with_file_name("ignore"));
    if let Some(excludes) = explicit.or(fallback) {
        let excludes = if excludes.is_absolute() {
            excludes
        } else {
            work_tree.join(excludes)
        };
        let patterns = read_patterns(&excludes, "", fold)?;
        if !patterns.is_empty() {
            layers.push(patterns);
        }
    }
    let mut info_paths = vec![git_dir.join("info").join("exclude")];
    let common_info = common_dir.join("info").join("exclude");
    if !info_paths.contains(&common_info) {
        info_paths.push(common_info);
    }
    for info_path in info_paths {
        let patterns = read_patterns(&info_path, "", fold)?;
        if !patterns.is_empty() {
            layers.push(patterns);
        }
    }
    let mut out = Vec::new();
    walk(work_tree, "", tracked, &mut layers, &mut out, fold)?;
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_negation_directory_and_double_star_patterns() {
        let Some(negated) = Pattern::parse("!logs/keep.log", "") else {
            return;
        };
        assert!(negated.negated);
        assert!(negated.matches("logs/keep.log", false));
        let Some(build) = Pattern::parse("build/", "") else {
            return;
        };
        assert!(build.matches("a/build", true));
        assert!(!build.matches("a/build", false));
        let Some(nested) = Pattern::parse("a/**/b.txt", "") else {
            return;
        };
        assert!(nested.matches("a/b.txt", false));
        assert!(nested.matches("a/x/y/b.txt", false));
        assert!(!nested.matches("a/x/y/c.txt", false));
        let Some(inside) = Pattern::parse("out/**", "") else {
            return;
        };
        assert!(!inside.matches("out", true));
        assert!(inside.matches("out/a", false));
    }
}
