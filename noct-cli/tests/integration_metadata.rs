//! CLI tests for the M7 / Phase 8 shared integration metadata.
//!
//! Tier 1 stays byte-compatible; tiers 2-5 carry opt-in, Experimental,
//! provenance, and integration descriptors from manifest into lock, and
//! `audit`/`doc`/`check` surface (or refuse) them without re-deriving.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn noct_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_noct"))
}

fn run_cli_in(dir: &Path, args: &[&str]) -> Output {
    let child = Command::new(noct_bin())
        .args(args)
        .current_dir(dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("failed to spawn noct binary");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(std::time::Duration::from_secs(15)) {
        Ok(Ok(out)) => out,
        Ok(Err(error)) => panic!("failed waiting on noct binary: {error}"),
        Err(_) => panic!("TIMEOUT: `noct {}`", args.join(" ")),
    }
}

fn scratch() -> (PathBuf, PathBuf) {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "noctivue-integration-metadata-{}-{id}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    (dir.clone(), dir)
}

fn cleanup(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

const APP_MANIFEST: &str = "package:\n    name: app\n    version: 1.0.0\n";
const SIBLING_MANIFEST: &str = "package:\n    name: sibling\n    version: 0.3.5\n";
const HASH: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn sibling_project(dir: &Path) {
    std::fs::create_dir_all(dir.join("sibling")).unwrap();
    std::fs::write(dir.join("nestpkg.nvpm"), APP_MANIFEST).unwrap();
    std::fs::write(dir.join("sibling").join("nestpkg.nvpm"), SIBLING_MANIFEST).unwrap();
}

#[test]
fn add_foreign_runtime_path_records_opt_in_and_audit_surfaces_it() {
    let (dir, _) = scratch();
    sibling_project(&dir);
    let out = run_cli_in(
        &dir,
        &[
            "add",
            "sibling",
            "--path",
            "sibling",
            "--tier",
            "foreign-runtime",
            "--opt-in",
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let manifest = std::fs::read_to_string(dir.join("nestpkg.nvpm")).unwrap();
    let lock = std::fs::read_to_string(dir.join("nestpkg.lock")).unwrap();
    assert!(manifest.contains("tier: foreign-runtime"));
    assert!(manifest.contains("opt_in: true"));
    assert!(lock.contains("tier: foreign-runtime"));
    assert!(lock.contains("opt_in: true"), "lock:\n{lock}");

    let audit = run_cli_in(&dir, &["audit"]);
    assert_eq!(audit.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&audit.stdout);
    assert!(stdout.contains("opt_in"), "header missing: {stdout}");
    assert!(stdout.contains("provenance"), "header missing: {stdout}");
    assert!(
        stdout.contains("foreign-runtime (opt-in, outside default trust)"),
        "tier boundary missing: {stdout}"
    );
    assert!(
        stdout.contains("outside the default trust class"),
        "{stdout}"
    );
    // The opt_in column value for this row is `yes`.
    assert!(
        stdout
            .lines()
            .any(|line| line.contains("sibling") && line.contains(" yes ")),
        "opt_in column missing: {stdout}"
    );
    cleanup(&dir);
}

#[test]
fn add_cxx_shim_marks_experimental_in_manifest_lock_and_audit() {
    let (dir, _) = scratch();
    sibling_project(&dir);
    let out = run_cli_in(
        &dir,
        &["add", "sibling", "--path", "sibling", "--tier", "cxx-shim"],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let manifest = std::fs::read_to_string(dir.join("nestpkg.nvpm")).unwrap();
    let lock = std::fs::read_to_string(dir.join("nestpkg.lock")).unwrap();
    assert!(
        manifest.contains("experimental: true"),
        "manifest:\n{manifest}"
    );
    assert!(lock.contains("experimental: true"), "lock:\n{lock}");

    let audit = run_cli_in(&dir, &["audit"]);
    let stdout = String::from_utf8_lossy(&audit.stdout);
    assert!(stdout.contains("cxx-shim (experimental)"), "{stdout}");
    cleanup(&dir);
}

#[test]
fn path_dependency_copies_provider_owned_integration_into_the_lock() {
    let (dir, _) = scratch();
    std::fs::create_dir_all(dir.join("sibling")).unwrap();
    std::fs::write(dir.join("nestpkg.nvpm"), APP_MANIFEST).unwrap();
    std::fs::write(
        dir.join("sibling").join("nestpkg.nvpm"),
        format!(
            "package:\n    name: sibling\n    version: 0.3.5\n    integration:\n        artifacts:\n            any:\n                path: lib/libsibling.a\n                content: {HASH}\n        descriptor:\n            kind: c-headers\n            headers:\n                - include/sibling.h\n"
        ),
    )
    .unwrap();

    let out = run_cli_in(
        &dir,
        &["add", "sibling", "--path", "sibling", "--tier", "c-shim"],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let manifest = std::fs::read_to_string(dir.join("nestpkg.nvpm")).unwrap();
    let lock = std::fs::read_to_string(dir.join("nestpkg.lock")).unwrap();
    for metadata in ["integration:", "lib/libsibling.a", "include/sibling.h"] {
        assert!(manifest.contains(metadata), "manifest missing {metadata}");
        assert!(lock.contains(metadata), "lock missing {metadata}");
    }
    cleanup(&dir);
}

#[test]
fn doc_reports_tier_opt_in_provenance_and_runtime_requirements() {
    let (dir, _) = scratch();
    std::fs::write(dir.join("main.nv"), "/// Demo.\nfn main():\n    pass\n").unwrap();
    std::fs::write(dir.join("nestpkg.nvpm"), APP_MANIFEST).unwrap();
    let lock = format!(
        "lock_version: 1\npackages:\n    semver_js:\n        version: 7.7.2\n        source: registry\n        content: {HASH}\n        tier: foreign-runtime\n        opt_in: true\n        signed_by: key:1\n        integration:\n            artifacts:\n                any:\n                    path: dist/semver.js\n                    content: {HASH}\n            descriptor:\n                kind: foreign-runtime\n                runtime: node\n                version: 20.19.0\n                bindings: bindings.json\n            provenance:\n                record: provenance.json\n                origin: registry\n            build:\n                kind: prebuilt\n"
    );
    std::fs::write(dir.join("nestpkg.lock"), lock).unwrap();
    let out = run_cli_in(&dir, &["doc", "main.nv"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    for fragment in [
        "## Dependencies",
        "foreign-runtime (outside default trust)",
        "opt_in yes",
        "signed_by `key:1`",
        "provenance `provenance.json`",
        "runtime `node 20.19.0` (packaging/startup required)",
        "bindings `bindings.json`",
        "artifact `any` -> `dist/semver.js`",
        "reviewable build `prebuilt`",
    ] {
        assert!(
            stdout.contains(fragment),
            "missing `{fragment}` in:\n{stdout}"
        );
    }
    let audit = run_cli_in(&dir, &["audit"]);
    assert_eq!(
        audit.status.code(),
        Some(0),
        "stderr: {}",
        String::from_utf8_lossy(&audit.stderr)
    );
    assert!(
        String::from_utf8_lossy(&audit.stdout).contains("bindings bindings.json"),
        "audit should report the provider bindings path:\n{}",
        String::from_utf8_lossy(&audit.stdout)
    );
    cleanup(&dir);
}

#[test]
fn malformed_integration_metadata_is_rejected_with_an_actionable_diagnostic() {
    let (dir, _) = scratch();
    let manifest = "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    libpng:\n        version: 1.0.0\n        tier: c-shim\n        integration:\n            link:\n                flags:\n                    - -lfoo; rm -rf /\n";
    std::fs::write(dir.join("nestpkg.nvpm"), manifest).unwrap();
    let out = run_cli_in(&dir, &["check"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("link flag"), "stderr:\n{stderr}");
    assert!(stderr.contains("allowlist"), "stderr:\n{stderr}");
    cleanup(&dir);
}

#[test]
fn check_detects_opt_in_and_integration_lock_drift() {
    let (dir, _) = scratch();
    let manifest = "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    semver_js:\n        version: 7.7.2\n        tier: foreign-runtime\n        opt_in: true\n        integration:\n            descriptor:\n                kind: foreign-runtime\n                runtime: node\n                version: 20.19.0\n                bindings: bindings.json\n";
    std::fs::write(dir.join("nestpkg.nvpm"), manifest).unwrap();
    let lock = format!(
        "lock_version: 1\npackages:\n    semver_js:\n        version: 7.7.2\n        source: registry\n        content: {HASH}\n        tier: foreign-runtime\n        opt_in: true\n        signed_by: key:1\n        integration:\n            descriptor:\n                kind: foreign-runtime\n                runtime: node\n                version: 20.19.0\n                bindings: bindings.json\n"
    );
    let lock_path = dir.join("nestpkg.lock");
    std::fs::write(&lock_path, &lock).unwrap();
    assert_eq!(run_cli_in(&dir, &["check"]).status.code(), Some(0));

    std::fs::write(&lock_path, lock.replace("        opt_in: true\n", "")).unwrap();
    let out = run_cli_in(&dir, &["check"]);
    assert_eq!(out.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("foreign-runtime") && stderr.contains("opt_in: true"),
        "stderr:\n{stderr}"
    );
    cleanup(&dir);
}
