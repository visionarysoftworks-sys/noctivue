//! Content-store location for the editor.
//!
//! The store layout is a toolchain concern owned by `noct-cli/src/store.rs`;
//! the compiler only receives it as a package root. The LSP cannot depend on
//! the CLI binary, so this mirrors the one rule the resolver needs: the
//! per-OS data home, with `NOCT_STORE` as the override. Keep the two in sync
//! when the layout changes.

use std::path::PathBuf;

/// Where the global content store lives.
///
/// `NOCT_STORE` wins (hermetic tests and unusual layouts). Otherwise the
/// per-OS data home:
///
/// | Platform | Default root |
/// |----------|--------------|
/// | Windows  | `%APPDATA%\noctivue`, else `%USERPROFILE%\.noctivue` |
/// | macOS    | `~/Library/Application Support/noctivue` |
/// | Linux/other | `$XDG_DATA_HOME/noctivue`, else `~/.local/share/noctivue` |
pub fn store_root() -> PathBuf {
    if let Ok(dir) = std::env::var("NOCT_STORE") {
        if !dir.is_empty() {
            return PathBuf::from(dir);
        }
    }
    if let Some(default) = platform_root() {
        return default;
    }
    PathBuf::from(".").join(".noctivue")
}

#[cfg(windows)]
fn platform_root() -> Option<PathBuf> {
    if let Ok(appdata) = std::env::var("APPDATA") {
        if !appdata.is_empty() {
            return Some(PathBuf::from(appdata).join("noctivue"));
        }
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        if !profile.is_empty() {
            return Some(PathBuf::from(profile).join(".noctivue"));
        }
    }
    None
}

#[cfg(target_os = "macos")]
fn platform_root() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok().filter(|h| !h.is_empty())?;
    Some(
        PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join("noctivue"),
    )
}

#[cfg(not(any(windows, target_os = "macos")))]
fn platform_root() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_DATA_HOME") {
        if !dir.is_empty() {
            return Some(PathBuf::from(dir).join("noctivue"));
        }
    }
    let home = std::env::var("HOME").ok().filter(|h| !h.is_empty())?;
    Some(
        PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("noctivue"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_override_wins() {
        // Safe here: no other test in this crate reads NOCT_STORE, and the
        // value is restored immediately (std::env is process-global).
        let previous = std::env::var_os("NOCT_STORE");
        std::env::set_var("NOCT_STORE", "C:/tmp/noct-store");
        assert_eq!(store_root(), PathBuf::from("C:/tmp/noct-store"));
        match previous {
            Some(value) => std::env::set_var("NOCT_STORE", value),
            None => std::env::remove_var("NOCT_STORE"),
        }
    }
}
