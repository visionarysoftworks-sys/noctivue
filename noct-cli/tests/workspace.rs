use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn noct_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_noct"))
}

fn scratch_dir() -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("noctivue-workspace-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create workspace directory");
    dir
}

fn run_cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(noct_bin())
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run noct")
}

fn write_member(root: &Path, path: &str, name: &str) {
    let member = root.join(path);
    std::fs::create_dir_all(member.join("lib")).expect("create member source tree");
    std::fs::create_dir_all(member.join("tests")).expect("create member tests");
    std::fs::write(
        member.join("nestpkg.nvpm"),
        format!("package:\n    name: {name}\n    version: 0.1.0\n"),
    )
    .expect("write package manifest");
    std::fs::write(
        member.join("lib/main.nv"),
        format!("main():\n    println(\"from {name}\")\n"),
    )
    .expect("write member entry");
    std::fs::write(
        member.join("tests/main_test.nv"),
        "main():\n    println(\"member test ran\")\n",
    )
    .expect("write member test");
}

fn cleanup(path: &Path) {
    let _ = std::fs::remove_dir_all(path);
}

#[test]
fn workspace_root_routes_build_run_and_tests_by_member() {
    let root = scratch_dir();
    std::fs::write(
        root.join("nestpkg.workspace"),
        "workspace:\n    members:\n        - apps/alpha\n        - apps/beta\n",
    )
    .expect("write workspace manifest");
    write_member(&root, "apps/alpha", "alpha");
    write_member(&root, "apps/beta", "beta");

    let missing_selection = run_cli(&root, &["run"]);
    assert_eq!(missing_selection.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&missing_selection.stderr).contains("--package <name>"));

    let selected_run = run_cli(&root, &["run", "--package", "alpha"]);
    assert_eq!(
        selected_run.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&selected_run.stderr)
    );
    assert!(String::from_utf8_lossy(&selected_run.stdout).contains("from alpha"));

    let selected_build = run_cli(&root, &["build", "--package", "beta", "--emit-nir"]);
    assert_eq!(
        selected_build.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&selected_build.stderr)
    );
    assert!(root
        .join(".noct/artifacts/debug/target-independent/nir/ir/beta/main.nvir")
        .is_file());
    assert!(!root.join("apps/beta/lib/main.nvir").exists());

    let member_build = run_cli(&root.join("apps/beta"), &["build", "--emit-nir"]);
    assert_eq!(
        member_build.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&member_build.stdout),
        String::from_utf8_lossy(&member_build.stderr)
    );
    let member_output = String::from_utf8_lossy(&member_build.stdout);
    assert!(member_output.contains("workspace member `beta`"));
    assert!(!member_output.contains("workspace member `alpha`"));

    let all_tests = run_cli(&root, &["test"]);
    assert_eq!(
        all_tests.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&all_tests.stdout),
        String::from_utf8_lossy(&all_tests.stderr)
    );
    let output = String::from_utf8_lossy(&all_tests.stdout);
    assert!(output.contains("Testing workspace member `alpha`"));
    assert!(output.contains("Testing workspace member `beta`"));

    let selected_tests = run_cli(&root, &["test", "--package", "beta"]);
    assert_eq!(selected_tests.status.code(), Some(0));
    let output = String::from_utf8_lossy(&selected_tests.stdout);
    assert!(output.contains("Testing workspace member `beta`"));
    assert!(!output.contains("Testing workspace member `alpha`"));

    cleanup(&root);
}

#[test]
fn workspace_add_and_member_commands_share_the_root_lockfile() {
    let root = scratch_dir();
    std::fs::write(
        root.join("nestpkg.workspace"),
        "workspace:\n    members:\n        - apps/alpha\n        - libs/sibling\n",
    )
    .expect("write workspace manifest");
    write_member(&root, "apps/alpha", "alpha");
    write_member(&root, "libs/sibling", "sibling");

    let added = run_cli(
        &root,
        &[
            "add",
            "sibling",
            "--path",
            "../../libs/sibling",
            "--package",
            "alpha",
        ],
    );
    assert_eq!(
        added.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&added.stderr)
    );
    assert!(root.join("nestpkg.lock").is_file());
    assert!(!root.join("apps/alpha/nestpkg.lock").exists());

    let member_run = run_cli(&root.join("apps/alpha"), &["run"]);
    assert_eq!(
        member_run.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&member_run.stderr)
    );

    cleanup(&root);
}

#[test]
fn workspace_rejects_conflicting_sources_for_one_dependency_name() {
    let root = scratch_dir();
    std::fs::write(
        root.join("nestpkg.workspace"),
        "workspace:\n    members:\n        - apps/alpha\n        - apps/beta\n",
    )
    .expect("write workspace manifest");
    write_member(&root, "apps/alpha", "alpha");
    write_member(&root, "apps/beta", "beta");
    for path in ["vendor/first", "vendor/second"] {
        std::fs::create_dir_all(root.join(path)).expect("create path dependency");
        std::fs::write(
            root.join(path).join("nestpkg.nvpm"),
            "package:\n    name: sibling\n    version: 0.1.0\n",
        )
        .expect("write path dependency manifest");
    }

    let first = run_cli(
        &root,
        &[
            "add",
            "sibling",
            "--path",
            "../../vendor/first",
            "--package",
            "alpha",
        ],
    );
    assert_eq!(first.status.code(), Some(0));
    let second = run_cli(
        &root,
        &[
            "add",
            "sibling",
            "--path",
            "../../vendor/second",
            "--package",
            "beta",
        ],
    );
    assert_eq!(second.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&second.stderr).contains("incompatible sources"),
        "stderr:\n{}",
        String::from_utf8_lossy(&second.stderr)
    );

    cleanup(&root);
}

#[test]
fn workspace_inheritance_check_build_order_and_excludes_work_together() {
    let root = scratch_dir();
    std::fs::write(
        root.join("nestpkg.workspace"),
        "workspace:\n    members:\n        - apps/app\n        - libs/z_core\n    dependencies:\n        z_core:\n            version: =0.1.0\n            path: libs/z_core\n",
    )
    .expect("write workspace manifest");
    write_member(&root, "apps/app", "app");
    write_member(&root, "libs/z_core", "z_core");
    std::fs::write(
        root.join("apps/app/nestpkg.nvpm"),
        "package:\n    name: app\n    version: 0.1.0\ndependencies:\n    z_core:\n        workspace: true\n",
    )
    .expect("write inherited dependency");
    std::fs::create_dir_all(root.join("libs/other")).expect("create added path dependency");
    std::fs::write(
        root.join("libs/other/nestpkg.nvpm"),
        "package:\n    name: other\n    version: 0.1.0\n",
    )
    .expect("write added dependency manifest");

    let check_before_lock = run_cli(&root, &["check"]);
    assert_eq!(
        check_before_lock.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&check_before_lock.stderr)
    );

    let added = run_cli(
        &root,
        &[
            "add",
            "other",
            "--path",
            "../../libs/other",
            "--package",
            "app",
        ],
    );
    assert_eq!(
        added.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let app_manifest =
        std::fs::read_to_string(root.join("apps/app/nestpkg.nvpm")).expect("read app manifest");
    assert!(app_manifest.contains("workspace: true"));

    let check_after_add = run_cli(&root, &["check"]);
    assert_eq!(
        check_after_add.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&check_after_add.stdout),
        String::from_utf8_lossy(&check_after_add.stderr)
    );

    let build = run_cli(&root, &["build", "--workspace", "--emit-nir"]);
    assert_eq!(
        build.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let build_output = String::from_utf8_lossy(&build.stdout);
    let core_position = build_output
        .find("Building workspace member `z_core`")
        .expect("dependency member is built");
    let app_position = build_output
        .find("Building workspace member `app`")
        .expect("dependent member is built");
    assert!(core_position < app_position, "build order:\n{build_output}");
    for package in ["z_core", "app"] {
        assert!(root
            .join(format!(
                ".noct/artifacts/debug/target-independent/nir/ir/{package}/main.nvir"
            ))
            .is_file());
    }

    let selected_app = run_cli(&root, &["build", "--package", "app", "--emit-nir"]);
    assert_eq!(
        selected_app.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&selected_app.stdout),
        String::from_utf8_lossy(&selected_app.stderr)
    );
    let selected_output = String::from_utf8_lossy(&selected_app.stdout);
    let core_position = selected_output
        .find("workspace member `z_core`")
        .expect("selected build includes the path dependency");
    let app_position = selected_output
        .find("workspace member `app`")
        .expect("selected build includes the requested member");
    assert!(
        core_position < app_position,
        "build order:\n{selected_output}"
    );

    let excluded_dependency = run_cli(
        &root,
        &[
            "build",
            "--package",
            "app",
            "--exclude",
            "z_core",
            "--emit-nir",
        ],
    );
    assert_eq!(excluded_dependency.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&excluded_dependency.stderr)
        .contains("depends on excluded member `z_core`"));

    let conflicting_output = run_cli(&root, &["build", "--workspace", "--emit-nir=shared.nvir"]);
    assert_eq!(conflicting_output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&conflicting_output.stderr)
        .contains("explicit artifact paths cannot be reused"));
    assert!(!root.join("shared.nvir").exists());

    let excluded_build = run_cli(&root, &["build", "--exclude", "app", "--emit-nir"]);
    assert_eq!(
        excluded_build.status.code(),
        Some(0),
        "stderr:\n{}",
        String::from_utf8_lossy(&excluded_build.stderr)
    );
    let excluded_output = String::from_utf8_lossy(&excluded_build.stdout);
    assert!(
        excluded_output.contains("workspace member `z_core`"),
        "output:\n{excluded_output}"
    );
    assert!(
        !excluded_output.contains("workspace member `app`"),
        "output:\n{excluded_output}"
    );

    let tests = run_cli(&root, &["test"]);
    assert_eq!(
        tests.status.code(),
        Some(0),
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&tests.stdout),
        String::from_utf8_lossy(&tests.stderr)
    );
    let test_output = String::from_utf8_lossy(&tests.stdout);
    let core_position = test_output
        .find("Testing workspace member `z_core`")
        .expect("dependency tests run");
    let app_position = test_output
        .find("Testing workspace member `app`")
        .expect("dependent tests run");
    assert!(core_position < app_position, "test order:\n{test_output}");

    let missing_run_package = run_cli(&root, &["run"]);
    let error = String::from_utf8_lossy(&missing_run_package.stderr);
    assert!(error.contains("Available workspace members: app, z_core"));

    cleanup(&root);
}

#[test]
fn workspace_check_fails_when_shared_registry_dependency_has_no_lock() {
    let root = scratch_dir();
    std::fs::write(
        root.join("nestpkg.workspace"),
        "workspace:\n    members:\n        - apps/app\n    dependencies:\n        shared_lib: 1.2.0\n",
    )
    .expect("write workspace manifest");
    write_member(&root, "apps/app", "app");
    std::fs::write(
        root.join("apps/app/nestpkg.nvpm"),
        "package:\n    name: app\n    version: 0.1.0\ndependencies:\n    shared_lib:\n        workspace: true\n",
    )
    .expect("write inherited dependency manifest");

    let check = run_cli(&root, &["check"]);
    assert_eq!(check.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&check.stderr).contains("lockfile missing"),
        "stderr:\n{}",
        String::from_utf8_lossy(&check.stderr)
    );

    cleanup(&root);
}
