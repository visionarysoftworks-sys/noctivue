//! Shared dependency-closure fetching for `noct get` and `noct fetch`.
//!
//! Both commands must make the same claim about what is on disk, so the
//! per-package loop, verification rules, path handling and problem collection
//! live here once. The callers own lockfile policy (does a lock already exist?
//! may it be written?) and final reporting.

use std::path::Path;

use crate::manifest::{LockedPackage, Lockfile, Source};
use crate::registry::{fetch_locked, open_index_spec, Registry};
use crate::store::{Store, StoreState};

/// What ended up happening to each package in the closure.
#[derive(Default)]
pub(crate) struct Tally {
    pub fetched: usize,
    pub verified: usize,
    pub skipped: usize,
}

/// Where a missing registry package may be fetched from.
///
/// `Lazy` is the important one for `noct fetch`: opening an index performs
/// I/O (and for HTTPS may touch the network), so a closure that is already
/// fully verified must never open one. Validation and opening happen only on
/// the first package that actually needs fetching.
pub(crate) enum IndexSource<'a> {
    /// No index is available (`noct get` without `--index`).
    None,
    /// An index the caller already opened (for example after resolving a
    /// stale lock).
    Ready(&'a dyn Registry),
    /// An index spec to validate and open on first use.
    Lazy { spec: &'a str },
}

/// Fetch and verify every package a lockfile names.
///
/// Prints one line per package in the same order `noct get` always used:
/// path sources first, then registry packages. Returns the counts plus any
/// problems found; an empty problem list means every package was processed,
/// not necessarily that the final on-disk gate passed (the caller runs
/// `check_store_current` as its own final check).
pub(crate) fn fetch_closure(
    lock: &Lockfile,
    command: &str,
    store: &Store,
    keys: &Path,
    index: IndexSource<'_>,
) -> (Tally, Vec<String>) {
    let mut registry: Vec<&LockedPackage> = Vec::new();
    let mut paths: Vec<(&LockedPackage, &String)> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    for pkg in &lock.packages {
        match &pkg.source {
            Source::Registry => {
                if pkg.content.is_none() {
                    problems.push(format!(
                        "lock entry `{}` has no content hash — refusing to fetch bytes the lock cannot verify (run `noct add` to re-resolve it)",
                        pkg.name
                    ));
                } else {
                    registry.push(pkg);
                }
            }
            Source::Path(path) => paths.push((pkg, path)),
            Source::Git { url, .. } => problems.push(format!(
                "cannot fetch `{}@{}`: git source {url} needs a network fetch (deferred — no git bytes are ever cached or verified)",
                pkg.name, pkg.version
            )),
        }
    }

    let mut tally = Tally::default();
    for (pkg, source_path) in &paths {
        let full =
            match crate::workspace::resolve_path_dependency(Path::new("."), &pkg.name, source_path) {
                Ok(path) => path,
                Err(error) => {
                    problems.push(error);
                    continue;
                }
            };
        if full.is_dir() {
            tally.skipped += 1;
            println!(
                "{} {} skipped (path source: {} — already on disk, nothing to fetch)",
                pkg.name, pkg.version, source_path
            );
        } else {
            problems.push(format!(
                "`{}@{}` path source `{}` is not a directory (it is your tree — `{command}` never fetches it, and the closure is not satisfied without it)",
                pkg.name, pkg.version, source_path
            ));
        }
    }

    // Opened lazily, at most once, and only when a package is actually missing.
    let mut lazy_index: Option<Box<dyn Registry>> = None;
    let mut lazy_error: Option<String> = None;

    for pkg in &registry {
        match store.state(pkg) {
            StoreState::Ready => {
                tally.verified += 1;
                println!("{} {} verified", pkg.name, pkg.version);
            }
            StoreState::NeedsFetch(reason) => {
                // A local copy that EXISTS and failed verification is a
                // repair, and repairs are announced: the user just learned
                // their store is not what the lock says.
                let on_disk = store.tree_path_for(pkg).is_some_and(|tree| tree.exists())
                    || crate::store::content_hex(pkg.content.as_deref().unwrap_or_default())
                        .is_some_and(|hex| store.archive_path(hex).exists());
                if on_disk {
                    println!(
                        "{} {} local copy rejected ({}); refetching",
                        pkg.name, pkg.version, reason
                    );
                }
                let idx: Option<&dyn Registry> = match &index {
                    IndexSource::Ready(idx) => Some(*idx),
                    IndexSource::None => None,
                    IndexSource::Lazy { spec } => {
                        if lazy_index.is_none() && lazy_error.is_none() {
                            match open_index_spec(spec) {
                                Ok(opened) => lazy_index = Some(opened),
                                Err(error) => lazy_error = Some(error),
                            }
                        }
                        if let Some(error) = lazy_error.as_deref() {
                            problems.push(format!(
                                "`{}@{}` is not in the local store ({reason}); {error} (pass --index <path|https-url> or set NOCT_REGISTRY_INDEX)",
                                pkg.name, pkg.version
                            ));
                            continue;
                        }
                        lazy_index.as_deref()
                    }
                };
                let Some(idx) = idx else {
                    problems.push(format!(
                        "`{}@{}` is not in the local store ({reason}); pass --index <dir> to fetch it (no default registry exists)",
                        pkg.name, pkg.version
                    ));
                    continue;
                };
                // `rotate_key` is deliberately NOT exposed: re-recording a
                // publisher key is an explicit, out-of-band-verified act
                // (`noct add --rotate-key`), never a side effect of a bulk
                // fetch.
                match fetch_locked(pkg, idx, store, keys, false) {
                    Ok(()) => {
                        tally.fetched += 1;
                        println!("{} {} fetched", pkg.name, pkg.version);
                    }
                    Err(error) => problems.push(format!("`{}@{}`: {error}", pkg.name, pkg.version)),
                }
            }
        }
    }

    (tally, problems)
}
