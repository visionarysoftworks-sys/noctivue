//! Bounded, deterministic discovery of `*.nv` files under a set of roots.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

/// Walk `roots` recursively and return every `*.nv` file, sorted by path.
///
/// Matching rules:
///
/// - A root that is a file is included when its extension is exactly `nv`.
/// - A root that is a directory is walked recursively.
/// - A directory entry is skipped when an exclude string matches its file
///   name: exact match, prefix match, or shell-style glob (`*` and `?`).
///   Matching is case-sensitive on every platform so a scan is reproducible.
/// - Symbolic links are not followed (neither files nor directories), which
///   keeps a cyclic link from turning the walk into an infinite one.
///
/// Paths are canonicalized when possible so they compare equal with the paths
/// produced by the module graph. A root that cannot be read is an error: the
/// caller asked for it explicitly, so it must not silently contribute nothing.
pub(crate) fn discover_files(
    roots: &[PathBuf],
    excludes: &[String],
) -> Result<Vec<PathBuf>, String> {
    let mut found = BTreeSet::new();
    for root in roots {
        let metadata = fs::metadata(root)
            .map_err(|e| format!("cannot read root `{}`: {e}", root.display()))?;
        if metadata.is_file() {
            if is_nv(root) {
                found.insert(canonical(root));
            }
        } else if metadata.is_dir() {
            walk_dir(root, excludes, &mut found)?;
        }
    }
    Ok(found.into_iter().collect())
}

/// Recursively collect `*.nv` files below `dir`.
fn walk_dir(dir: &Path, excludes: &[String], found: &mut BTreeSet<PathBuf>) -> Result<(), String> {
    let entries =
        fs::read_dir(dir).map_err(|e| format!("cannot read directory `{}`: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read `{}`: {e}", dir.display()))?;
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            // The entry vanished between listing and stat; skip it rather than
            // failing the whole scan over a race.
            Err(_) => continue,
        };
        if file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if file_type.is_dir() {
            let name = entry.file_name();
            if !is_excluded(&name, excludes) {
                walk_dir(&path, excludes, found)?;
            }
        } else if file_type.is_file() && is_nv(&path) {
            found.insert(canonical(&path));
        }
    }
    Ok(())
}

/// Whether a directory entry name is excluded.
///
/// An exclude matches when it equals the name, is a prefix of it, or matches
/// it as a shell-style glob containing `*`/`?`. The prefix rule is what makes
/// `target` also cover `target-debug`; the glob rule covers patterns such as
/// `*.cache`.
pub(crate) fn is_excluded(name: &OsStr, excludes: &[String]) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    excludes.iter().any(|pattern| {
        name == pattern
            || name.starts_with(pattern.as_str())
            || ((pattern.contains('*') || pattern.contains('?')) && glob_match(pattern, name))
    })
}

/// Whether a path has the `nv` extension.
fn is_nv(path: &Path) -> bool {
    path.extension() == Some(OsStr::new("nv"))
}

/// Canonicalize when possible, otherwise keep the path as given.
fn canonical(path: &Path) -> PathBuf {
    match fs::canonicalize(path) {
        Ok(path) => path,
        Err(_) => path.to_path_buf(),
    }
}

/// Minimal shell-style matcher supporting `*` (any run) and `?` (one char).
fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut star_text = 0usize;
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            star_text = t;
            p += 1;
        } else if let Some(star_pos) = star {
            p = star_pos + 1;
            star_text += 1;
            t = star_text;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}
