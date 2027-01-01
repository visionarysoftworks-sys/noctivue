//! CLI tests for `noct create` (project-creation spec, minimal slice).
//!
//! Each case runs `create` inside a scratch temp dir (the command
//! creates `./<name>/` under the CWD) and asserts exact tree bytes,
//! refusal behavior, and — strongest of all — that the generated
//! project actually RUNS (`noct run` on its entry point and smoke).
//! Follows the `add.rs`/`fmt.rs` temp-dir harness pattern.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn noct_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_noct"))
}

const CASE_TIMEOUT_SECS: u64 = 30;

fn run_cli_in(dir: &Path, args: &[&str]) -> Output {
    run_cli_with_stdlib(dir, args, None)
}

fn run_cli_with_stdlib(dir: &Path, args: &[&str], stdlib: Option<&Path>) -> Output {
    let mut command = Command::new(noct_bin());
    command
        .args(args)
        .current_dir(dir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(stdlib) = stdlib {
        command.env("NOCT_STDLIB", stdlib);
    }
    let child = command.spawn().expect("failed to spawn noct binary");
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

fn scratch_dir() -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("noctivue-create-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn cleanup(dir: &PathBuf) {
    let _ = std::fs::remove_dir_all(dir);
}

fn copy_dir_all(source: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let path = entry.path();
        let target = destination.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&path, &target)?;
        } else if entry.file_type()?.is_file() {
            std::fs::copy(path, target)?;
        } else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("unsupported package entry `{}`", path.display()),
            ));
        }
    }
    Ok(())
}

fn read(dir: &Path, rel: &str) -> String {
    std::fs::read_to_string(dir.join(rel)).expect("read back generated file")
}

// ── Cases ───────────────────────────────────────────────────────────────────

#[test]
fn create_generates_canonical_tree_byte_exact() {
    let dir = scratch_dir();
    let out = run_cli_in(&dir, &["create", "hello_world"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "create exit != 0. stderr:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let root = dir.join("hello_world");
    assert_eq!(
        read(&dir, "hello_world/nestpkg.nvpm"),
        "package:\n    name: hello_world\n    version: 0.1.0\n    description: Created with `noct create`.\n"
    );
    assert_eq!(
        read(&dir, "hello_world/lib/main.nv"),
        "# hello_world — created by `noct create`.\nshift main():\n    println(\"Hello from hello_world!\")\n"
    );
    assert_eq!(
        read(&dir, "hello_world/tests/main_test.nv"),
        "# Smoke test for hello_world (run: noct run tests/main_test.nv or noct test).\nderive double(x: Int) -> Int:\n    x * 2\n\nshift main():\n    assert(double(21) == 42, \"double works\")\n    println(\"tests ok\")\n"
    );
    assert_eq!(
        read(&dir, "hello_world/docs/overview.md"),
        "# hello_world — overview\n\nShort project documentation lives here.\n"
    );
    assert_eq!(
        read(&dir, "hello_world/README.md"),
        "# hello_world\n\nCreated with `noct create`.\n\n`assets/app-icons/noctivue.png` is the default application icon source. Replace it with a square PNG to brand this project; `noct build` generates the Android, web, and Windows icon sizes from it.\n\nRun and check it from this directory:\n\n    noct run\n    noct test\n    noct fmt --check lib/main.nv tests/main_test.nv\n    noct lint\n    noct build\n"
    );
    assert!(root.join("assets/app-icons/noctivue.png").is_file());
    assert!(root
        .join("assets/app-icons/android/res/mipmap-mdpi/ic_launcher.png")
        .is_file());
    assert!(root.join("assets/app-icons/windows/noctivue.ico").is_file());
    assert!(root
        .join("assets/app-icons/web/icons/icon-512.png")
        .is_file());
    assert_eq!(
        read(&dir, "hello_world/.gitignore"),
        "# Noctivue toolchain state: workspace artifacts and resolver\n\
         # caches. All reproducible from\n\
         # `nestpkg.nvpm` + `nestpkg.lock`; never commit it.\n\
         .noct/\n\
         \n\
         # Build artifacts: native executables and compiled/IR output\n\
         # (STYLE_GUIDE.md 6.7 — generated, not source).\n\
         *.exe\n\
         *.nvc\n\
         *.nvir\n\
         *.wasm\n\
         \n\
         # Secrets: `*.nv.env` files hold local credentials. `noct run`\n\
         # auto-loads them (process env always wins), so they belong in\n\
         # your environment or a secret store — never in the repository\n\
         # (ADR-017, DEPLOYMENT.md 4).\n\
         *.nv.env\n"
    );
    // No lockfile (established by add/build, never invented empty),
    // no target/platform extras (minimal stays minimal).
    assert!(!root.join("nestpkg.lock").exists());
    assert!(!root.join("windows").exists());
    cleanup(&dir);
}

/// The `.gitignore` must ignore the right things AND, just as
/// importantly, must not ignore the two things that are supposed to be
/// committed: the lockfile (the reproducibility contract, TOOLCHAIN.md
/// §3 / DEPLOYMENT.md §1) and `vendor/` (the committed offline hatch).
/// A `.gitignore` that over-reaches is its own kind of bug: it silently
/// trades reproducible builds for a tidy status line.
#[test]
fn scaffolded_gitignore_keeps_the_lockfile_and_vendor_tracked() {
    let dir = scratch_dir();
    assert_eq!(
        run_cli_in(&dir, &["create", "demo_app"]).status.code(),
        Some(0)
    );
    let ignore = read(&dir, "demo_app/.gitignore");

    let patterns: Vec<&str> = ignore
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    for expected in [".noct/", "*.exe", "*.nvc", "*.nvir", "*.wasm", "*.nv.env"] {
        assert!(
            patterns.contains(&expected),
            "`.gitignore` must ignore `{expected}`, got:\n{ignore}"
        );
    }
    for must_track in ["nestpkg.lock", "vendor", "nestpkg.nvpm", "lib"] {
        assert!(
            !patterns.contains(&must_track),
            "`.gitignore` must NOT ignore `{must_track}` (it is meant to be committed):\n{ignore}"
        );
    }
    cleanup(&dir);
}

#[test]
fn create_output_runs_and_tests_pass() {
    let dir = scratch_dir();
    assert_eq!(
        run_cli_in(&dir, &["create", "demo_app"]).status.code(),
        Some(0)
    );
    // Entry point runs.
    let out = run_cli_in(&dir, &["run", "demo_app/lib/main.nv"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "entry point failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Hello from demo_app!\n"
    );
    let out = run_cli_in(&dir.join("demo_app"), &["run"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "default project entry failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Hello from demo_app!\n"
    );
    let out = run_cli_in(&dir.join("demo_app"), &["run-vm"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "default VM project entry failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Hello from demo_app!\n"
    );
    for command in ["ast", "diagnostics"] {
        let out = run_cli_in(&dir.join("demo_app"), &[command]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "default `{command}` failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            String::from_utf8_lossy(&out.stdout).contains("lib/main.nv"),
            "default `{command}` did not inspect the project entry: {}",
            String::from_utf8_lossy(&out.stdout)
        );
    }
    let out = run_cli_in(&dir.join("demo_app"), &["lint"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "default project lint failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = run_cli_in(&dir.join("demo_app"), &["doc"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "default project documentation failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    std::fs::write(
        dir.join("demo_app/lib/main.nv"),
        "extern \"C\" export fn value() -> Int:\n    42\n\nmain():\n    return\n",
    )
    .expect("write wasm entry");
    let out = run_cli_in(&dir.join("demo_app"), &["build", "--emit-wasm"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "default project build failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        dir.join(
            "demo_app/.noct/artifacts/debug/wasm32-unknown-unknown/wasm/module/demo_app/main.wasm"
        )
        .is_file(),
        "build without a source path must emit into the managed artifact tree"
    );
    // Smoke test passes (exit 0 proves its asserts).
    let out = run_cli_in(&dir, &["run", "demo_app/tests/main_test.nv"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "smoke failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "tests ok\n");
    let out = run_cli_in(&dir.join("demo_app"), &["test"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "project-aware test command failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let out = run_cli_in(&dir.join("demo_app"), &["lint", "lib/main.nv"]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "project lint failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Generated manifest parses under the package rules.
    let out = run_cli_in(&dir, &["diagnostics", "demo_app/lib/main.nv"]);
    assert_eq!(out.status.code(), Some(0));
    cleanup(&dir);
}

#[test]
fn built_in_ui_import_needs_no_manifest_dependency() {
    let dir = scratch_dir();
    assert_eq!(
        run_cli_in(&dir, &["create", "ui_app"]).status.code(),
        Some(0)
    );
    let project = dir.join("ui_app");
    let sdk_stdlib = dir.join("sdk").join("lib").join("noctivue").join("stdlib");
    let package_lib = sdk_stdlib.join("packages").join("ui").join("lib");
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf();
    let source_lib = workspace
        .join("stdlib")
        .join("packages")
        .join("ui")
        .join("lib");
    let source_stdlib = workspace.join("stdlib");
    copy_dir_all(&source_stdlib, &sdk_stdlib).expect("stage standard library in SDK layout");
    copy_dir_all(&source_lib, &package_lib).expect("stage UI package in SDK layout");
    let barrel = package_lib.join("main.nv");
    let mut staged_barrel = std::fs::read_to_string(&barrel).expect("read staged UI barrel");
    staged_barrel.push_str("\nexport fn sdk_layout_marker() -> Int:\n    73\n");
    std::fs::write(&barrel, staged_barrel).expect("mark the staged SDK copy");

    let source = "import @ui\n\nmain():\n    let save = ui::button(ui::canvas.rect(0, 0, 160, 40), \"Save\")\n    println(ui::widget.accessibility_name(save))\n    println(\"sdk:{ui::sdk_layout_marker()}\")\n    if ui::strings.string_contains_ascii_case_insensitive(\"TextField\", \"field\"):\n        println(\"matched\")\n    else:\n        println(\"unexpected miss\")\n    if ui::strings.string_contains_ascii_case_insensitive(\"TextField\", \"grid\"):\n        println(\"unexpected match\")\n    else:\n        println(\"not matched\")\n";
    std::fs::write(project.join("lib/main.nv"), source).expect("write project entry");

    let before_manifest =
        std::fs::read_to_string(project.join("nestpkg.nvpm")).expect("read manifest");
    let out = run_cli_with_stdlib(&project, &["run"], Some(&sdk_stdlib));
    assert_eq!(
        out.status.code(),
        Some(0),
        "built-in import failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Save"), "unexpected output:\n{stdout}");
    assert!(
        stdout.contains("sdk:73"),
        "did not use the staged SDK package:\n{stdout}"
    );
    assert!(
        stdout.contains("matched\nnot matched"),
        "the facade did not expose working string search helpers:\n{stdout}"
    );
    assert_eq!(
        std::fs::read_to_string(project.join("nestpkg.nvpm")).expect("reread manifest"),
        before_manifest,
        "built-in imports must not add package dependencies"
    );
    cleanup(&dir);
}

#[test]
fn create_template_ci_adds_a_real_ci_workflow() {
    let dir = scratch_dir();
    assert_eq!(
        run_cli_in(&dir, &["create", "ci_app", "--template", "ci"])
            .status
            .code(),
        Some(0)
    );
    let workflow = dir.join("ci_app/.github/workflows/ci.yml");
    assert!(workflow.is_file(), "CI template workflow must be generated");
    let text = std::fs::read_to_string(workflow).expect("read generated workflow");
    assert!(text.contains("repository: visionarysoftworks-sys/noctivue"));
    assert!(text.contains("path: .noctivue-toolchain"));
    assert!(text
        .contains("--locked --manifest-path .noctivue-toolchain/Cargo.toml -p noct-cli -- test"));
    assert!(text.contains("-- build --out .noct/ci-smoke"));
    assert!(text.contains("-- run\n"));
    assert!(!text.contains("cargo build --workspace"));
    assert!(!text.contains("cargo test --workspace"));
    cleanup(&dir);
}

/// The scaffolded tree must already be in `noct fmt`'s canonical form.
///
/// This is the invariant that broke once already: the templates shipped
/// with legacy `//!` comments and declarations, and with a line-broken
/// body where the formatter renders sibling statements `;`-joined
/// (DECISIONS.md Issue 5 gives the formatter ownership of
/// semicolon placement). Every new project then failed `noct fmt
/// --check` — the FIRST gate of the second-developer loop
/// (`e2e.rs::second_developer_loop_…`). Asserting it here catches
/// template/formatter drift at the source instead of one suite away.
#[test]
fn scaffolded_tree_is_already_fmt_clean() {
    let dir = scratch_dir();
    assert_eq!(
        run_cli_in(&dir, &["create", "demo_app"]).status.code(),
        Some(0)
    );
    let out = run_cli_in(
        &dir,
        &[
            "fmt",
            "--check",
            "demo_app/lib/main.nv",
            "demo_app/tests/main_test.nv",
        ],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "a freshly scaffolded project must be fmt-clean:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    cleanup(&dir);
}

#[test]
fn create_refuses_bad_names_and_existing_paths() {
    let dir = scratch_dir();
    for bad in ["Hello", "9lives", "has-dash", "core"] {
        let out = run_cli_in(&dir, &["create", bad]);
        assert_eq!(out.status.code(), Some(1), "{bad} must fail");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("invalid project name"),
            "{bad} must cite the naming rule, got:\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            !dir.join(bad).exists(),
            "failed create must leave nothing behind"
        );
    }
    // Missing name.
    let out = run_cli_in(&dir, &["create"]);
    assert_eq!(out.status.code(), Some(1));

    // Existing destination (file or dir) is refused.
    assert_eq!(
        run_cli_in(&dir, &["create", "taken"]).status.code(),
        Some(0)
    );
    let out = run_cli_in(&dir, &["create", "taken"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("already exists"));
    std::fs::write(dir.join("afile"), b"x").expect("write sentinel");
    let out = run_cli_in(&dir, &["create", "afile"]);
    assert_eq!(out.status.code(), Some(1));
    cleanup(&dir);
}

#[test]
fn create_is_deterministic() {
    let dir = scratch_dir();
    assert_eq!(run_cli_in(&dir, &["create", "same"]).status.code(), Some(0));
    let first: Vec<(String, String)> = ["nestpkg.nvpm", "lib/main.nv", "tests/main_test.nv"]
        .iter()
        .map(|f| (f.to_string(), read(&dir, &format!("same/{f}"))))
        .collect();
    cleanup(&dir);
    let dir = scratch_dir();
    assert_eq!(run_cli_in(&dir, &["create", "same"]).status.code(), Some(0));
    for (file, content) in &first {
        assert_eq!(
            &read(&dir, &format!("same/{file}")),
            content,
            "{file} differs across runs"
        );
    }
    cleanup(&dir);
}
