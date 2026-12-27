//! CLI tests for `noct fetch`.
//!
//! Offline only: every case builds a signed file index plus scratch project
//! tree(s), runs `noct fetch` against them, and asserts exit status, output,
//! lockfile bytes, manifest bytes, and the global content store contents.
//! `NOCT_KEYS` and `NOCT_STORE` are pinned inside the scratch tree on every
//! invocation, and `NOCT_REGISTRY_INDEX` is cleared unless a case sets it, so
//! the real user state and the production network are never touched.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn noct_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_noct"))
}

const CASE_TIMEOUT_SECS: u64 = 15;
const SEED: [u8; 32] = [0x42; 32];
const KEY_ID: &str = "key:4242";

struct Scratch {
    base: PathBuf,
    dir: PathBuf,
    keys: PathBuf,
}

fn scratch() -> Scratch {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let base = std::env::temp_dir().join(format!("noctivue-fetch-{}-{id}", std::process::id()));
    let dir = base.join("work");
    let keys = base.join("keys");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(&keys).unwrap();
    Scratch { base, dir, keys }
}

fn store_of(scratch: &Scratch) -> PathBuf {
    scratch.base.join("store")
}

fn stored_tree(scratch: &Scratch, name: &str, version: &str) -> PathBuf {
    let point = store_of(scratch)
        .join("points")
        .join(format!("{name}-{version}.point"));
    let relative =
        std::fs::read_to_string(&point).unwrap_or_else(|e| panic!("read {}: {e}", point.display()));
    store_of(scratch).join(relative.trim())
}

fn store_entry_count(scratch: &Scratch, sub: &str) -> usize {
    std::fs::read_dir(store_of(scratch).join(sub))
        .map(|entries| entries.count())
        .unwrap_or(0)
}

fn cleanup(scratch: &Scratch) {
    if scratch.base.exists() {
        make_tree_writable(&scratch.base);
        std::fs::remove_dir_all(&scratch.base).unwrap();
    }
}

fn make_tree_writable(path: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        if let Ok(entries) = std::fs::read_dir(path) {
            for entry in entries.flatten() {
                make_tree_writable(&entry.path());
            }
        }
    }
    let mut permissions = meta.permissions();
    if permissions.readonly() {
        permissions.set_readonly(false);
        std::fs::set_permissions(path, permissions)
            .unwrap_or_else(|error| panic!("make {} writable: {error}", path.display()));
    }
}

fn make_file_writable(file: &Path) {
    let mut permissions = std::fs::metadata(file)
        .unwrap_or_else(|e| panic!("stat {}: {e}", file.display()))
        .permissions();
    assert!(
        permissions.readonly(),
        "{} should have landed read-only",
        file.display()
    );
    permissions.set_readonly(false);
    std::fs::set_permissions(file, permissions)
        .unwrap_or_else(|e| panic!("clear read-only on {}: {e}", file.display()));
}

fn run_cli(
    scratch: &Scratch,
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &str)],
) -> Output {
    let mut command = Command::new(noct_bin());
    command
        .args(args)
        .current_dir(cwd)
        .env("NOCT_KEYS", &scratch.keys)
        .env("NOCT_STORE", store_of(scratch))
        .env_remove("NOCT_REGISTRY_INDEX");
    for (key, value) in env {
        command.env(key, value);
    }
    let child = command
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("failed to spawn noct binary");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(std::time::Duration::from_secs(CASE_TIMEOUT_SECS)) {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => panic!("failed waiting on noct binary: {e}"),
        Err(_) => panic!(
            "TIMEOUT (>{CASE_TIMEOUT_SECS}s): `noct {}` hung",
            args.join(" ")
        ),
    }
}

fn run_fetch(scratch: &Scratch, cwd: &Path, args: &[&str], index: Option<&Path>) -> Output {
    let index_text = index.map(|path| path.to_string_lossy().to_string());
    let mut env: Vec<(&str, &str)> = Vec::new();
    if let Some(index) = &index_text {
        env.push(("NOCT_REGISTRY_INDEX", index.as_str()));
    }
    run_cli(scratch, cwd, args, &env)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut out = String::from("sha256:");
    for b in Sha256::digest(bytes) {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// (name, version, &[(dep-name, req, tier)], &[(path, content)]).
type Pkg<'a> = (
    &'a str,
    &'a str,
    &'a [(&'a str, &'a str, &'a str)],
    &'a [(&'a str, &'a str)],
);

fn build_index(base: &Path, pkgs: &[Pkg]) -> PathBuf {
    let root = base.join("index");
    let sk = SigningKey::from_bytes(&SEED);
    let pubkey = hex(&sk.verifying_key().to_bytes());
    std::fs::create_dir_all(root.join("_keys")).unwrap();
    std::fs::write(
        root.join("_keys").join(format!("{KEY_ID}.pub")),
        format!("{pubkey}\n"),
    )
    .unwrap();
    for (name, version, deps, files) in pkgs {
        let vdir = root.join(name).join(version);
        std::fs::create_dir_all(&vdir).unwrap();
        let mut manifest = format!("package:\n    name: {name}\n    version: {version}\n");
        if !deps.is_empty() {
            manifest.push_str("dependencies:\n");
            for (dname, req, tier) in *deps {
                if *tier == "native" {
                    manifest.push_str(&format!("    {dname}: {req}\n"));
                } else {
                    let opt = if *tier == "foreign-runtime" {
                        "\n        opt_in: true"
                    } else {
                        ""
                    };
                    manifest.push_str(&format!(
                        "    {dname}:\n        version: {req}\n        tier: {tier}{opt}\n"
                    ));
                }
            }
        }
        std::fs::write(vdir.join("manifest.nvpm"), &manifest).unwrap();
        let mut tarball = Vec::new();
        for (path, content) in *files {
            tarball.extend_from_slice(&(path.len() as u32).to_le_bytes());
            tarball.extend_from_slice(path.as_bytes());
            tarball.extend_from_slice(&(content.len() as u64).to_le_bytes());
            tarball.extend_from_slice(content.as_bytes());
        }
        let hash = sha256_hex(&tarball);
        let payload = format!("noctivue-publish-v1:{name}@{version}:{hash}");
        let sig = hex(&sk.sign(payload.as_bytes()).to_bytes());
        std::fs::write(vdir.join("pkg.bin"), &tarball).unwrap();
        std::fs::write(vdir.join("pkg.hash"), format!("{hash}\n")).unwrap();
        std::fs::write(vdir.join("pkg.sig"), format!("{sig}\n")).unwrap();
        std::fs::write(vdir.join("pkg.key"), format!("{KEY_ID}\n")).unwrap();
    }
    root
}

/// `mid@0.5.0` depends on `leaf *` and `leaf@1.4.0` is the highest satisfying
/// version, so resolving `mid` pulls in the two-package transitive closure.
fn closure_index(base: &Path) -> PathBuf {
    build_index(
        base,
        &[
            ("leaf", "1.0.0", &[], &[("lib.nv", "a")]),
            ("leaf", "1.4.0", &[], &[("lib/main.nv", "hi")]),
            ("leaf", "2.0.0", &[], &[("lib.nv", "c")]),
            (
                "mid",
                "0.5.0",
                &[("leaf", "1.0.0", "native")],
                &[("lib.nv", "m")],
            ),
        ],
    )
}

fn write_manifest(dir: &Path, extra: &str) {
    std::fs::write(
        dir.join("nestpkg.nvpm"),
        format!("package:\n    name: myapp\n    version: 0.1.0\n{extra}"),
    )
    .unwrap();
}

fn read(dir: &Path, rel: &str) -> String {
    std::fs::read_to_string(dir.join(rel)).expect("read back file")
}

fn write_sibling(dir: &Path, path: &str, name: &str, version: &str) {
    let sibling = dir.join(path);
    std::fs::create_dir_all(&sibling).unwrap();
    std::fs::write(
        sibling.join("nestpkg.nvpm"),
        format!("package:\n    name: {name}\n    version: {version}\n"),
    )
    .unwrap();
}

// ── Cases ───────────────────────────────────────────────────────────────────

#[test]
fn fetch_resolves_and_fetches_the_closure_without_touching_the_manifest() {
    let scratch = scratch();
    let index = closure_index(&scratch.base);
    write_manifest(&scratch.dir, "\ndependencies:\n    mid: 0.5.0\n");
    let manifest_before = read(&scratch.dir, "nestpkg.nvpm");

    let out = run_fetch(&scratch, &scratch.dir, &["fetch"], Some(&index));
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("leaf 1.4.0 fetched"), "got:\n{stdout}");
    assert!(stdout.contains("mid 0.5.0 fetched"), "got:\n{stdout}");
    assert!(
        stdout.contains("fetch: 2 fetched, 0 verified, 0 skipped (2 locked packages"),
        "got:\n{stdout}"
    );

    assert_eq!(read(&scratch.dir, "nestpkg.nvpm"), manifest_before);
    let lock = read(&scratch.dir, "nestpkg.lock");
    assert!(lock.contains("leaf:"), "lock:\n{lock}");
    assert!(lock.contains("version: 1.4.0"), "lock:\n{lock}");
    assert!(lock.contains("mid:"), "lock:\n{lock}");
    assert!(lock.contains("version: 0.5.0"), "lock:\n{lock}");
    assert_eq!(
        read(&stored_tree(&scratch, "leaf", "1.4.0"), "lib/main.nv"),
        "hi"
    );
    assert_eq!(read(&stored_tree(&scratch, "mid", "0.5.0"), "lib.nv"), "m");
    assert_eq!(store_entry_count(&scratch, "archives"), 2);
    assert_eq!(store_entry_count(&scratch, "trees"), 2);
    assert!(
        !scratch.dir.join(".noct/cache").exists()
            && !scratch.dir.join(".noct/packages").exists(),
        "fetched content must live in the global store, not the project tree"
    );
    cleanup(&scratch);
}

#[test]
fn fetch_reuses_a_current_lock_without_opening_an_index() {
    let scratch = scratch();
    let index = closure_index(&scratch.base);
    write_manifest(&scratch.dir, "\ndependencies:\n    mid: 0.5.0\n");
    let idx = index.to_string_lossy().to_string();
    let first = run_cli(
        &scratch,
        &scratch.dir,
        &["fetch", "--index", &idx],
        &[],
    );
    assert_eq!(
        first.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let lock_before = read(&scratch.dir, "nestpkg.lock");

    // Move the index away AND point the env override at a missing path: a
    // current lock whose closure is verified must not open or validate any
    // index (and must never fall back to the production network in this test).
    std::fs::rename(&index, scratch.base.join("index-away")).unwrap();
    let bad_env = scratch.base.join("missing-index");
    let bad_env = bad_env.to_string_lossy().to_string();
    let second = run_cli(
        &scratch,
        &scratch.dir,
        &["fetch"],
        &[("NOCT_REGISTRY_INDEX", bad_env.as_str())],
    );
    assert_eq!(
        second.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&second.stderr)
    );
    let stdout = String::from_utf8_lossy(&second.stdout);
    assert!(stdout.contains("leaf 1.4.0 verified"), "got:\n{stdout}");
    assert!(stdout.contains("mid 0.5.0 verified"), "got:\n{stdout}");
    assert!(
        stdout.contains("fetch: 0 fetched, 2 verified, 0 skipped (2 locked packages"),
        "got:\n{stdout}"
    );
    assert!(
        !stdout.contains("new publisher key"),
        "the fetch path must not run for verified packages:\n{stdout}"
    );
    assert_eq!(read(&scratch.dir, "nestpkg.lock"), lock_before);
    cleanup(&scratch);
}

#[test]
fn fetch_explicit_index_overrides_the_environment() {
    let scratch = scratch();
    let index = closure_index(&scratch.base);
    write_manifest(&scratch.dir, "\ndependencies:\n    mid: 0.5.0\n");
    let idx = index.to_string_lossy().to_string();
    let index_flag = format!("--index={idx}");
    let bad_env = scratch.base.join("not-an-index");
    let bad_env = bad_env.to_string_lossy().to_string();
    let out = run_cli(
        &scratch,
        &scratch.dir,
        &["fetch", &index_flag],
        &[("NOCT_REGISTRY_INDEX", bad_env.as_str())],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(scratch.dir.join("nestpkg.lock").is_file());
    cleanup(&scratch);
}

#[test]
fn fetch_refreshes_a_stale_lock_and_reports_cached_packages_as_verified() {
    let scratch = scratch();
    let index = closure_index(&scratch.base);
    write_manifest(&scratch.dir, "\ndependencies:\n    mid: 0.5.0\n");
    let idx = index.to_string_lossy().to_string();
    let first = run_cli(
        &scratch,
        &scratch.dir,
        &["fetch", "--index", &idx],
        &[],
    );
    assert_eq!(first.status.code(), Some(0));
    let old_lock = read(&scratch.dir, "nestpkg.lock");
    assert!(old_lock.contains("version: 1.4.0"));

    // Adding an exact leaf requirement makes the old lock stale. Resolution
    // moves leaf down to 1.0.0 while mid stays at 0.5.0 and remains cached.
    write_manifest(
        &scratch.dir,
        "\ndependencies:\n    mid: 0.5.0\n    leaf: =1.0.0\n",
    );
    let manifest_before = read(&scratch.dir, "nestpkg.nvpm");
    let second = run_fetch(&scratch, &scratch.dir, &["fetch"], Some(&index));
    assert_eq!(
        second.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&second.stderr)
    );
    let stdout = String::from_utf8_lossy(&second.stdout);
    assert!(stdout.contains("leaf 1.0.0 fetched"), "got:\n{stdout}");
    assert!(stdout.contains("mid 0.5.0 verified"), "got:\n{stdout}");
    assert!(
        stdout.contains("fetch: 1 fetched, 1 verified, 0 skipped (2 locked packages"),
        "got:\n{stdout}"
    );
    let new_lock = read(&scratch.dir, "nestpkg.lock");
    assert!(new_lock.contains("version: 1.0.0"), "lock:\n{new_lock}");
    assert!(!new_lock.contains("version: 1.4.0"), "lock:\n{new_lock}");
    assert_eq!(read(&scratch.dir, "nestpkg.nvpm"), manifest_before);
    cleanup(&scratch);
}

#[test]
fn fetch_leaves_no_lock_when_a_fresh_fetch_fails() {
    let scratch = scratch();
    let index = closure_index(&scratch.base);
    write_manifest(&scratch.dir, "\ndependencies:\n    leaf: =1.0.0\n");
    // Resolution reads pkg.hash (still valid), so this fails in the fetch
    // hash check after resolution, before any lockfile write.
    std::fs::write(index.join("leaf/1.0.0/pkg.bin"), b"evil").unwrap();

    let out = run_fetch(&scratch, &scratch.dir, &["fetch"], Some(&index));
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("hash mismatch"), "got:\n{stderr}");
    assert!(stderr.contains("leaf@1.0.0"), "got:\n{stderr}");
    assert!(
        stderr.contains("the lock was not modified"),
        "got:\n{stderr}"
    );
    assert!(
        !scratch.dir.join("nestpkg.lock").exists(),
        "a failed fresh fetch must not create a lockfile"
    );
    assert_eq!(store_entry_count(&scratch, "trees"), 0);
    assert_eq!(store_entry_count(&scratch, "archives"), 0);
    cleanup(&scratch);
}

#[test]
fn fetch_leaves_a_stale_lock_byte_identical_when_refetch_fails() {
    let scratch = scratch();
    let index = closure_index(&scratch.base);
    write_manifest(&scratch.dir, "\ndependencies:\n    mid: 0.5.0\n");
    let idx = index.to_string_lossy().to_string();
    let first = run_cli(
        &scratch,
        &scratch.dir,
        &["fetch", "--index", &idx],
        &[],
    );
    assert_eq!(first.status.code(), Some(0));
    let old_lock = read(&scratch.dir, "nestpkg.lock");

    write_manifest(
        &scratch.dir,
        "\ndependencies:\n    mid: 0.5.0\n    leaf: =1.0.0\n",
    );
    std::fs::write(index.join("leaf/1.0.0/pkg.bin"), b"evil").unwrap();
    let out = run_fetch(&scratch, &scratch.dir, &["fetch"], Some(&index));
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("hash mismatch"), "got:\n{stderr}");
    assert_eq!(
        read(&scratch.dir, "nestpkg.lock"),
        old_lock,
        "the previous lock must stay byte-for-byte intact on failure"
    );
    cleanup(&scratch);
}

#[test]
fn fetch_repairs_a_tampered_store_tree_loudly() {
    let scratch = scratch();
    let index = closure_index(&scratch.base);
    write_manifest(&scratch.dir, "\ndependencies:\n    mid: 0.5.0\n");
    let idx = index.to_string_lossy().to_string();
    let first = run_cli(
        &scratch,
        &scratch.dir,
        &["fetch", "--index", &idx],
        &[],
    );
    assert_eq!(first.status.code(), Some(0));
    let lock_before = read(&scratch.dir, "nestpkg.lock");

    let tree = stored_tree(&scratch, "leaf", "1.4.0");
    make_file_writable(&tree.join("lib/main.nv"));
    std::fs::write(tree.join("lib/main.nv"), "evil").unwrap();

    let out = run_fetch(&scratch, &scratch.dir, &["fetch"], Some(&index));
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("leaf 1.4.0 local copy rejected"),
        "got:\n{stdout}"
    );
    assert!(
        stdout.contains("extracted tree hash mismatch"),
        "must name the reason:\n{stdout}"
    );
    assert!(stdout.contains("refetching"), "got:\n{stdout}");
    assert!(stdout.contains("leaf 1.4.0 fetched"), "got:\n{stdout}");
    assert!(stdout.contains("mid 0.5.0 verified"), "got:\n{stdout}");
    assert_eq!(
        read(&stored_tree(&scratch, "leaf", "1.4.0"), "lib/main.nv"),
        "hi"
    );
    assert_eq!(read(&scratch.dir, "nestpkg.lock"), lock_before);
    cleanup(&scratch);
}

#[test]
fn fetch_validates_and_skips_path_dependencies() {
    let scratch = scratch();
    let index = closure_index(&scratch.base);
    write_manifest(
        &scratch.dir,
        "\ndependencies:\n    mid: 0.5.0\n    sibling:\n        version: =0.3.5\n        path: sibling\n",
    );
    write_sibling(&scratch.dir, "sibling", "sibling", "0.3.5");

    let out = run_fetch(&scratch, &scratch.dir, &["fetch"], Some(&index));
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("sibling 0.3.5 skipped (path source: sibling"),
        "got:\n{stdout}"
    );
    assert!(stdout.contains("leaf 1.4.0 fetched"), "got:\n{stdout}");
    assert!(stdout.contains("mid 0.5.0 fetched"), "got:\n{stdout}");
    assert!(
        stdout.contains("fetch: 2 fetched, 0 verified, 1 skipped (3 locked packages"),
        "got:\n{stdout}"
    );
    let lock = read(&scratch.dir, "nestpkg.lock");
    assert!(lock.contains("path: sibling"), "lock:\n{lock}");
    assert!(
        !store_of(&scratch)
            .join("points/sibling-0.3.5.point")
            .exists(),
        "path sources never enter the store"
    );
    cleanup(&scratch);
}

#[test]
fn fetch_path_only_and_empty_manifests_need_no_index_or_lockfile() {
    let scratch = scratch();
    let missing = scratch.base.join("not-an-index");
    let missing = missing.to_string_lossy().to_string();

    write_manifest(&scratch.dir, "");
    let empty = run_cli(
        &scratch,
        &scratch.dir,
        &["fetch"],
        &[("NOCT_REGISTRY_INDEX", missing.as_str())],
    );
    assert_eq!(
        empty.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&empty.stderr)
    );
    assert!(String::from_utf8_lossy(&empty.stdout).contains("nothing to fetch"));
    assert!(!scratch.dir.join("nestpkg.lock").exists());

    write_manifest(
        &scratch.dir,
        "\ndependencies:\n    sibling:\n        version: =0.3.5\n        path: sibling\n",
    );
    write_sibling(&scratch.dir, "sibling", "sibling", "0.3.5");
    let path_only = run_cli(
        &scratch,
        &scratch.dir,
        &["fetch"],
        &[("NOCT_REGISTRY_INDEX", missing.as_str())],
    );
    assert_eq!(
        path_only.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&path_only.stderr)
    );
    let stdout = String::from_utf8_lossy(&path_only.stdout);
    assert!(
        stdout.contains("sibling 0.3.5 skipped (path source: sibling"),
        "got:\n{stdout}"
    );
    assert!(
        stdout.contains("no lockfile needed"),
        "path-only manifests should not create a lockfile:\n{stdout}"
    );
    assert!(!scratch.dir.join("nestpkg.lock").exists());
    cleanup(&scratch);
}

#[test]
fn fetch_resolves_dev_dependencies_too() {
    let scratch = scratch();
    let index = closure_index(&scratch.base);
    write_manifest(&scratch.dir, "\ndev_dependencies:\n    leaf: =1.4.0\n");

    let out = run_fetch(&scratch, &scratch.dir, &["fetch"], Some(&index));
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("leaf 1.4.0 fetched"), "got:\n{stdout}");
    let lock = read(&scratch.dir, "nestpkg.lock");
    assert!(lock.contains("leaf:"), "lock:\n{lock}");
    assert!(lock.contains("version: 1.4.0"), "lock:\n{lock}");
    cleanup(&scratch);
}

#[test]
fn fetch_refreshes_a_stale_path_only_lock_without_an_index() {
    let scratch = scratch();
    write_manifest(
        &scratch.dir,
        "\ndependencies:\n    sibling:\n        version: =0.3.5\n        path: sibling\n",
    );
    write_sibling(&scratch.dir, "sibling", "sibling", "0.3.5");
    std::fs::write(
        scratch.dir.join("nestpkg.lock"),
        "lock_version: 1\npackages:\n    sibling:\n        version: 0.2.0\n        source:\n            path: sibling\n        tier: native\n",
    )
    .unwrap();
    let missing = scratch.base.join("not-an-index");
    let missing = missing.to_string_lossy().to_string();

    let out = run_cli(
        &scratch,
        &scratch.dir,
        &["fetch"],
        &[("NOCT_REGISTRY_INDEX", missing.as_str())],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("sibling 0.3.5 skipped (path source: sibling"),
        "got:\n{stdout}"
    );
    assert!(stdout.contains("updated"), "got:\n{stdout}");
    let lock = read(&scratch.dir, "nestpkg.lock");
    assert!(lock.contains("version: 0.3.5"), "lock:\n{lock}");
    assert!(!lock.contains("version: 0.2.0"), "lock:\n{lock}");
    cleanup(&scratch);
}

#[test]
fn fetch_rejects_an_invalid_path_dependency_before_writing_a_lock() {
    let scratch = scratch();
    write_manifest(
        &scratch.dir,
        "\ndependencies:\n    sibling:\n        version: =0.3.5\n        path: sibling\n",
    );
    write_sibling(&scratch.dir, "sibling", "sibling", "0.2.0");

    let out = run_fetch(&scratch, &scratch.dir, &["fetch"], None);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("does not satisfy its requirement"),
        "got:\n{stderr}"
    );
    assert!(!scratch.dir.join("nestpkg.lock").exists());
    cleanup(&scratch);
}

#[test]
fn fetch_fails_loudly_for_git_dependencies() {
    let scratch = scratch();
    write_manifest(
        &scratch.dir,
        "\ndependencies:\n    pinned_git:\n        version: =1.1.0\n        git: https://example.com/repo\n",
    );
    let out = run_fetch(&scratch, &scratch.dir, &["fetch"], None);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("git source"), "got:\n{stderr}");
    assert!(stderr.contains("deferred"), "got:\n{stderr}");
    assert!(!scratch.dir.join("nestpkg.lock").exists());
    cleanup(&scratch);
}

#[test]
fn fetch_reports_unknown_packages_and_missing_indexes() {
    let scratch = scratch();
    let index = closure_index(&scratch.base);
    write_manifest(&scratch.dir, "\ndependencies:\n    missing_pkg: 1.0.0\n");
    let out = run_fetch(&scratch, &scratch.dir, &["fetch"], Some(&index));
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("unknown package"), "got:\n{stderr}");
    assert!(stderr.contains("missing_pkg"), "got:\n{stderr}");
    assert!(!scratch.dir.join("nestpkg.lock").exists());

    write_manifest(&scratch.dir, "\ndependencies:\n    mid: 0.5.0\n");
    let missing = scratch.base.join("no-such-index");
    let missing = missing.to_string_lossy().to_string();
    let out = run_cli(
        &scratch,
        &scratch.dir,
        &["fetch", "--index", missing.as_str()],
        &[],
    );
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("cannot read index"), "got:\n{stderr}");
    assert!(!scratch.dir.join("nestpkg.lock").exists());
    cleanup(&scratch);
}

#[test]
fn fetch_rejects_a_corrupt_lockfile_without_overwriting_it() {
    let scratch = scratch();
    let index = closure_index(&scratch.base);
    write_manifest(&scratch.dir, "\ndependencies:\n    mid: 0.5.0\n");
    let corrupt = "not a lockfile\n";
    std::fs::write(scratch.dir.join("nestpkg.lock"), corrupt).unwrap();
    let out = run_fetch(&scratch, &scratch.dir, &["fetch"], Some(&index));
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("invalid lockfile"), "got:\n{stderr}");
    assert!(stderr.contains("nestpkg.lock"), "got:\n{stderr}");
    assert_eq!(read(&scratch.dir, "nestpkg.lock"), corrupt);
    cleanup(&scratch);
}

#[test]
fn fetch_workspace_aggregates_members_and_writes_the_shared_root_lock() {
    let scratch = scratch();
    let index = closure_index(&scratch.base);
    let root = scratch.dir.clone();
    std::fs::write(
        root.join("nestpkg.workspace"),
        "workspace:\n    members:\n        - apps/alpha\n        - apps/beta\n        - libs/local\n",
    )
    .unwrap();
    for member in ["apps/alpha", "apps/beta", "libs/local"] {
        std::fs::create_dir_all(root.join(member)).unwrap();
    }
    std::fs::write(
        root.join("apps/alpha/nestpkg.nvpm"),
        "package:\n    name: alpha\n    version: 0.1.0\ndependencies:\n    mid: 0.5.0\n    local:\n        version: =0.1.0\n        path: ../../libs/local\n",
    )
    .unwrap();
    std::fs::write(
        root.join("apps/beta/nestpkg.nvpm"),
        "package:\n    name: beta\n    version: 0.1.0\ndependencies:\n    leaf: =1.0.0\n",
    )
    .unwrap();
    std::fs::write(
        root.join("libs/local/nestpkg.nvpm"),
        "package:\n    name: local\n    version: 0.1.0\n",
    )
    .unwrap();

    // Fetch from a member directory: the existing workspace helpers aggregate
    // all members and target the shared root lockfile.
    let out = run_fetch(
        &scratch,
        &root.join("apps/beta"),
        &["fetch"],
        Some(&index),
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("leaf 1.0.0 fetched"), "got:\n{stdout}");
    assert!(stdout.contains("mid 0.5.0 fetched"), "got:\n{stdout}");
    assert!(
        stdout.contains("local 0.1.0 skipped (path source: libs/local"),
        "got:\n{stdout}"
    );
    assert!(
        stdout.contains("fetch: 2 fetched, 0 verified, 1 skipped (3 locked packages"),
        "got:\n{stdout}"
    );
    assert!(root.join("nestpkg.lock").is_file());
    assert!(!root.join("apps/beta/nestpkg.lock").exists());
    let lock = std::fs::read_to_string(root.join("nestpkg.lock")).unwrap();
    assert!(lock.contains("path: libs/local"), "lock:\n{lock}");
    assert!(lock.contains("version: 1.0.0"), "lock:\n{lock}");
    assert!(lock.contains("version: 0.5.0"), "lock:\n{lock}");

    // Running from the workspace root reuses the same current lock offline.
    let missing = scratch.base.join("not-an-index");
    let missing = missing.to_string_lossy().to_string();
    let second = run_cli(
        &scratch,
        &root,
        &["fetch"],
        &[("NOCT_REGISTRY_INDEX", missing.as_str())],
    );
    assert_eq!(
        second.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&second.stderr)
    );
    assert!(String::from_utf8_lossy(&second.stdout).contains("2 verified, 1 skipped"));
    assert_eq!(
        std::fs::read_to_string(root.join("nestpkg.lock")).unwrap(),
        lock
    );
    cleanup(&scratch);
}

#[test]
fn fetch_rejects_bad_flags_and_prints_usage() {
    let scratch = scratch();
    write_manifest(&scratch.dir, "");
    for (args, needle) in [
        (vec!["fetch", "--index"], "--index requires"),
        (vec!["fetch", "--index="], "--index requires"),
        (vec!["fetch", "--bogus"], "unknown flag"),
        (vec!["fetch", "extra"], "unknown flag"),
        (
            vec!["fetch", "--index", "http://example.com/registry"],
            "cannot read index",
        ),
    ] {
        let out = run_cli(&scratch, &scratch.dir, &args, &[]);
        assert_eq!(out.status.code(), Some(1), "args: {args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(needle),
            "args {args:?}, stderr:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let out = run_cli(&scratch, &scratch.dir, &["fetch", "--help"], &[]);
    assert_eq!(out.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("usage: noct fetch"), "got:\n{stdout}");
    assert!(stdout.contains("NOCT_REGISTRY_INDEX"), "got:\n{stdout}");
    assert!(stdout.contains("nestpkg.lock"), "got:\n{stdout}");
    cleanup(&scratch);
}
