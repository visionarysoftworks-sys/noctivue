//! `noct fetch` — resolve the manifest's dependency closure and populate the
//! global content store.
//!
//! This is the one-shot consumer command: read `nestpkg.nvpm` (or every member
//! of a workspace), reuse `nestpkg.lock` when it is already current, otherwise
//! resolve registry dependencies against the signed registry index, fetch and
//! verify the whole closure, and only then write the lockfile. The manifest is
//! never modified.
//!
//! Index selection: explicit `--index <path|https-url>`, then the
//! `NOCT_REGISTRY_INDEX` environment variable, then the production HTTPS
//! catalog (`registry_config::DEFAULT_REGISTRY_URL`). The index is opened
//! lazily: a current lock whose closure is already verified needs no index and
//! no network.
//!
//! Discipline is shared with `noct get` through `closure::fetch_closure`:
//! every registry package goes through `registry::fetch_locked` (content hash
//! → TOFU key → signature → global store), verified packages are not
//! re-downloaded, local corruption is announced and repaired, `path` sources
//! are validated and skipped, and `git` sources fail loudly.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::closure::{fetch_closure, IndexSource, Tally};
use crate::manifest::{
    check_lock_current, parse_lockfile, serialize_lockfile, Lockfile, Source, Tier,
};
use crate::registry::open_index_spec;
use crate::store::{self, Store};

pub fn run(args: &[String]) -> i32 {
    let mut index_arg: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--index" {
            i += 1;
            if i >= args.len() {
                eprintln!(
                    "noct fetch: --index requires a path or HTTPS URL (usage: noct fetch [--index <path|https-url>])"
                );
                return 1;
            }
            index_arg = Some(args[i].clone());
        } else if let Some(p) = a.strip_prefix("--index=") {
            if p.is_empty() {
                eprintln!(
                    "noct fetch: --index requires a path or HTTPS URL (usage: noct fetch [--index <path|https-url>])"
                );
                return 1;
            }
            index_arg = Some(p.to_string());
        } else if a == "--help" || a == "-h" {
            print_usage();
            return 0;
        } else {
            eprintln!(
                "noct fetch: unknown flag `{a}` (usage: noct fetch [--index <path|https-url>])"
            );
            return 1;
        }
        i += 1;
    }

    // Explicitly passed indexes are validated up front (matching `noct get`);
    // the env/default spec is validated only if something actually has to be
    // fetched, so an offline fully-verified run stays offline.
    if let Some(spec) = &index_arg {
        if spec.is_empty() || (!spec.starts_with("https://") && !Path::new(spec).is_dir()) {
            eprintln!("noct fetch: cannot read index `{spec}` (not a directory or HTTPS URL)");
            return 1;
        }
    }

    // Workspace root or member: aggregate all members through the existing
    // workspace helper. Standalone package: parse the current directory's
    // manifest.
    let workspace_manifest = match crate::workspace::workspace_manifest(Path::new(".")) {
        Ok(manifest) => manifest,
        Err(error) => {
            eprintln!("noct fetch: {error}");
            return 1;
        }
    };
    let manifest = match workspace_manifest {
        Some(manifest) => manifest,
        None => {
            let text = match fs::read_to_string("nestpkg.nvpm") {
                Ok(text) => text,
                Err(error) => {
                    eprintln!("noct fetch: no nestpkg.nvpm in current directory: {error}");
                    return 1;
                }
            };
            match crate::workspace::parse_member_manifest(Path::new("."), &text) {
                Ok(manifest) => manifest,
                Err(error) => {
                    eprintln!("noct fetch: invalid manifest: {error}");
                    return 1;
                }
            }
        }
    };

    let lock_path = match crate::workspace::shared_lock_path(Path::new(".")) {
        Ok(Some(path)) => path,
        Ok(None) => PathBuf::from("nestpkg.lock"),
        Err(error) => {
            eprintln!("noct fetch: {error}");
            return 1;
        }
    };

    // Git fetching is not implemented: fail loudly before opening an index or
    // touching the store/lock.
    for dependency in manifest
        .dependencies
        .iter()
        .chain(&manifest.dev_dependencies)
    {
        if let Source::Git { url, .. } = &dependency.source {
            eprintln!(
                "noct fetch: cannot fetch `{}`: git source {url} needs a network fetch (deferred — no git bytes are ever cached or verified)",
                dependency.name
            );
            return 1;
        }
    }

    // Validate every manifest path dependency and build its canonical lock
    // entry. Standalone and workspace paths share this one helper.
    let path_entries = match crate::workspace::path_lock_entries(Path::new("."), &manifest) {
        Ok(entries) => entries,
        Err(error) => {
            eprintln!("noct fetch: {error}");
            return 1;
        }
    };

    let existing_lock = match fs::read_to_string(&lock_path) {
        Ok(text) => match parse_lockfile(&text) {
            Ok(lock) => Some(lock),
            Err(error) => {
                eprintln!(
                    "noct fetch: invalid lockfile {}: {error}",
                    lock_path.display()
                );
                return 1;
            }
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => {
            eprintln!("noct fetch: cannot read {}: {error}", lock_path.display());
            return 1;
        }
    };

    let current_lock = existing_lock
        .as_ref()
        .filter(|lock| check_lock_current(&manifest, lock).is_empty())
        .cloned();

    let store = Store::open();
    let keys = crate::registry::key_dir();

    if let Some(lock) = current_lock {
        // A current lock is the build input: fetch exactly what it pins and
        // never rewrite it. The index is opened only if something is missing.
        let spec = index_arg
            .clone()
            .unwrap_or_else(crate::registry_config::default_index_spec);
        let (tally, problems) = fetch_closure(
            &lock,
            "fetch",
            &store,
            &keys,
            IndexSource::Lazy { spec: &spec },
        );
        if !problems.is_empty() {
            return report_problems(&problems, &tally);
        }
        let gate = crate::registry::check_store_current(&lock, &store, true);
        if !gate.is_empty() {
            return report_gate(&gate);
        }
        println!(
            "fetch: {} fetched, {} verified, {} skipped ({} locked packages, store {})",
            tally.fetched,
            tally.verified,
            tally.skipped,
            lock.packages.len(),
            store.root().display()
        );
        if let Some(line) = store::trace_line("fetch") {
            eprintln!("{line}");
        }
        return 0;
    }

    let has_registry = manifest
        .dependencies
        .iter()
        .chain(&manifest.dev_dependencies)
        .any(|dependency| matches!(dependency.source, Source::Registry));

    if !has_registry {
        // No registry dependency needs resolving: validate/report path sources
        // without requiring an index or creating a lockfile for path-only
        // manifests. An existing stale lock (if any) is refreshed only after
        // validation succeeds.
        if path_entries.is_empty() {
            println!("fetch: nothing to fetch (no dependencies)");
            return 0;
        }
        let candidate = Lockfile {
            lock_version: 1,
            packages: path_entries,
        };
        let (tally, problems) =
            fetch_closure(&candidate, "fetch", &store, &keys, IndexSource::None);
        if !problems.is_empty() {
            return report_problems(&problems, &tally);
        }
        let refreshed = existing_lock.is_some();
        if refreshed {
            if let Err(error) = write_lock(&lock_path, &candidate) {
                eprintln!("noct fetch: {error}");
                return 1;
            }
        }
        if refreshed {
            println!(
                "fetch: 0 fetched, 0 verified, {} skipped (path dependencies only; {} updated, store {})",
                tally.skipped,
                lock_path.display(),
                store.root().display()
            );
        } else {
            println!(
                "fetch: 0 fetched, 0 verified, {} skipped (path dependencies only; no lockfile needed, store {})",
                tally.skipped,
                store.root().display()
            );
        }
        if let Some(line) = store::trace_line("fetch") {
            eprintln!("{line}");
        }
        return 0;
    }

    // Lock is missing or stale: resolve the registry closure against the
    // selected index. Default/fallback selection:
    // explicit --index -> NOCT_REGISTRY_INDEX -> production HTTPS catalog.
    let spec = index_arg
        .clone()
        .unwrap_or_else(crate::registry_config::default_index_spec);
    let index = match open_index_spec(&spec) {
        Ok(index) => index,
        Err(error) => {
            eprintln!("noct fetch: {error}");
            return 1;
        }
    };
    let resolved = match crate::registry::resolve(&manifest, index.as_ref()) {
        Ok(entries) => entries,
        Err(error) => {
            eprintln!("noct fetch: {error}");
            return 1;
        }
    };

    let mut packages = resolved;
    packages.extend(path_entries);
    packages.sort_by(|left, right| left.name.cmp(&right.name));
    for pkg in &mut packages {
        if pkg.tier == Tier::CxxShim {
            pkg.experimental = true;
        }
    }
    let candidate = Lockfile {
        lock_version: 1,
        packages,
    };

    // Fetch + verify everything BEFORE writing the lock. Any failure leaves
    // the old lockfile byte-for-byte untouched (and creates none if none
    // existed).
    let (tally, problems) = fetch_closure(
        &candidate,
        "fetch",
        &store,
        &keys,
        IndexSource::Ready(index.as_ref()),
    );
    if !problems.is_empty() {
        return report_problems(&problems, &tally);
    }
    let gate = crate::registry::check_store_current(&candidate, &store, true);
    if !gate.is_empty() {
        return report_gate(&gate);
    }
    if let Err(error) = write_lock(&lock_path, &candidate) {
        eprintln!("noct fetch: {error}");
        return 1;
    }

    println!(
        "fetch: {} fetched, {} verified, {} skipped ({} locked packages, store {})",
        tally.fetched,
        tally.verified,
        tally.skipped,
        candidate.packages.len(),
        store.root().display()
    );
    if let Some(line) = store::trace_line("fetch") {
        eprintln!("{line}");
    }
    0
}

fn write_lock(path: &Path, lock: &Lockfile) -> Result<(), String> {
    fs::write(path, serialize_lockfile(lock))
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

fn report_problems(problems: &[String], tally: &Tally) -> i32 {
    eprintln!(
        "noct fetch: {} problem(s) fetching the dependency closure:",
        problems.len()
    );
    for problem in problems {
        eprintln!("  - {problem}");
    }
    eprintln!(
        "noct fetch: {} fetched, {} verified, {} skipped before the failure; the lock was not modified",
        tally.fetched, tally.verified, tally.skipped
    );
    1
}

fn report_gate(gate: &[String]) -> i32 {
    eprintln!("noct fetch: fetch reported success but the store does not verify:");
    for problem in gate {
        eprintln!("  - {problem}");
    }
    1
}

fn print_usage() {
    println!("usage: noct fetch [--index <path|https-url>]");
    println!();
    println!("Read nestpkg.nvpm (or every member of a workspace), resolve the full");
    println!("dependency closure and fetch every package into the global content");
    println!("store (~/.noctivue by default, $NOCT_STORE to override).");
    println!();
    println!("When nestpkg.lock is already current it is reused as-is and nothing is");
    println!("re-resolved. A missing or stale lock is resolved against the registry");
    println!("index: the highest satisfying versions are chosen and the complete");
    println!("closure, including transitive registry dependencies, is fetched and");
    println!("verified before the canonical nestpkg.lock is written. On any failure");
    println!("the existing lockfile is left untouched. nestpkg.nvpm is never modified.");
    println!();
    println!("Verification is identical to `noct add` and `noct get`: every registry");
    println!("package is hash-checked, TOFU-key-checked and signature-checked before");
    println!("its bytes land, and the extracted tree is verified and read-only.");
    println!("Packages already present and verified are reported `verified`; a local");
    println!("copy that fails verification is refetched loudly. `path` sources are");
    println!("validated and skipped; `git` sources fail loud (network fetch deferred).");
    println!();
    println!("options:");
    println!("    --index <path|https-url>   registry index override (local file index,");
    println!("                    local registry clone, or HTTPS catalog URL)");
    println!("    -h, --help      print this message");
    println!();
    println!("Index selection when --index is omitted: NOCT_REGISTRY_INDEX, then the");
    println!("production HTTPS catalog. The index is opened lazily, so a current lock");
    println!("whose closure is already verified runs fully offline.");
    println!();
    println!("Per-package lines are `<name> <version> fetched|verified|skipped`,");
    println!("followed by a summary count. Exit 0 only if every locked registry");
    println!("package is present and verified (or there is nothing to fetch).");
}
