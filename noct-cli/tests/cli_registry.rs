//! CLI tests for `noct registry` (keys, verify, publish --dry-run).
//!
//! No network and no real publication: verification uses the local public
//! fixture copy of the installed catalog, and publish uses a deterministic test
//! seed supplied through `NOCT_REGISTRY_PUBLISHER_SEED`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static PINNED_ROOT: &str =
    "sha256:579443a1249d066377f7d66656bcde067acdf053dd4d15cf286df81fbc7f26fe";
const TEST_SEED: &str = "4242424242424242424242424242424242424242424242424242424242424242";
static NEXT_PROJECT_ID: AtomicU64 = AtomicU64::new(0);

fn noct_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_noct"))
}

fn manifest_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn fixture_index() -> PathBuf {
    manifest_dir().join("tests/fixtures/registry-production")
}

fn publish_project() -> PathBuf {
    let id = NEXT_PROJECT_ID.fetch_add(1, Ordering::Relaxed);
    let project = std::env::temp_dir().join(format!(
        "noct-registry-publish-test-{}-{id}",
        std::process::id()
    ));
    fs::create_dir_all(project.join("lib")).unwrap();
    fs::write(
        project.join("nestpkg.nvpm"),
        "package:\n    name: registry_publish_test\n    version: 1.0.0\n    description: Registry publish test fixture\n",
    )
    .unwrap();
    fs::write(
        project.join("lib/main.nv"),
        "main():\n    println(\"registry publish fixture\")\n",
    )
    .unwrap();
    project
}

fn run(args: &[&str], index: &Path) -> Output {
    Command::new(noct_bin())
        .args(args)
        .env("NOCT_REGISTRY_INDEX", index)
        .env("NOCT_REGISTRY_PUBLISHER_SEED", TEST_SEED)
        .output()
        .expect("failed to spawn noct binary")
}

fn output_text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

#[test]
fn registry_keys_prints_the_pinned_root_without_a_secret() {
    let output = run(&["registry", "keys"], &fixture_index());
    assert!(output.status.success(), "{}", output_text(&output));
    let text = output_text(&output);
    assert!(text.contains(PINNED_ROOT), "{text}");
    assert!(text.contains("private seeds are never printed"), "{text}");
    assert!(!text.contains(TEST_SEED), "test seed leaked into output");
}

#[test]
fn registry_verify_accepts_the_installed_catalog_fixture() {
    let output = run(&["registry", "verify"], &fixture_index());
    assert!(output.status.success(), "{}", output_text(&output));
    let text = output_text(&output);
    let catalog: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture_index().join("index/v1/catalog.json")).unwrap())
            .unwrap();
    let snapshot = catalog["snapshot_version"].as_u64().unwrap();
    assert!(
        !catalog["packages"].as_array().unwrap().is_empty(),
        "fixture catalog should contain package records"
    );
    assert!(text.contains(&format!("snapshot {snapshot}")), "{text}");
    assert!(text.contains(PINNED_ROOT), "{text}");
}

#[test]
fn registry_verify_rejects_a_tampered_catalog() {
    let scratch = std::env::temp_dir().join(format!("noct-registry-verify-{}", std::process::id()));
    let index = scratch.join("index");
    fs::create_dir_all(index.join("index/v1")).unwrap();
    fs::create_dir_all(index.join("keys")).unwrap();
    for relative in [
        "index/v1/catalog.json",
        "index/v1/catalog.sig",
        "keys/noctivue-production-root-2026.pub",
        "keys/noctivue-production-root-2026.fingerprint",
    ] {
        let bytes = fs::read(fixture_index().join(relative)).unwrap();
        fs::write(index.join(relative), bytes).unwrap();
    }
    let catalog_path = index.join("index/v1/catalog.json");
    let mut bytes = fs::read(&catalog_path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] = if bytes[last] == b'1' { b'2' } else { b'1' };
    fs::write(&catalog_path, bytes).unwrap();

    let output = run(&["registry", "verify"], &index);
    assert!(!output.status.success(), "tampered catalog was accepted");
    let text = output_text(&output);
    assert!(text.contains("verification failed"), "{text}");
    let _ = fs::remove_dir_all(&scratch);
}

#[test]
fn registry_publish_dry_run_changes_nothing() {
    let before = fs::read(fixture_index().join("index/v1/catalog.json")).unwrap();
    let project = publish_project();
    let project_arg = project.to_string_lossy().to_string();
    let output = run(
        &["registry", "publish", &project_arg, "--dry-run"],
        &fixture_index(),
    );
    assert!(output.status.success(), "{}", output_text(&output));
    let text = output_text(&output);
    assert!(text.contains("registry_publish_test@1.0.0"), "{text}");
    assert!(text.contains("sha256:"), "{text}");
    assert!(
        text.contains("release tag: registry_publish_test-1.0.0"),
        "{text}"
    );
    assert!(text.contains("dry run: nothing uploaded"), "{text}");
    let after = fs::read(fixture_index().join("index/v1/catalog.json")).unwrap();
    assert_eq!(before, after, "dry run mutated the catalog fixture");
    fs::remove_dir_all(project).unwrap();
}

#[test]
fn registry_publish_requires_explicit_yes_for_a_real_release() {
    let project = publish_project();
    let project_arg = project.to_string_lossy().to_string();
    let output = run(&["registry", "publish", &project_arg], &fixture_index());
    assert!(!output.status.success(), "real publish proceeded without --yes");
    assert!(
        output_text(&output).contains("requires --yes"),
        "{}",
        output_text(&output)
    );
    fs::remove_dir_all(project).unwrap();
}
