use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn clang_available() -> bool {
    Command::new("clang")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

#[test]
fn automatic_development_build_explains_its_cranelift_choice() {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("noctivue-auto-backend-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp directory");
    let source = dir.join("main.nv");
    let executable = dir.join(format!("auto-smoke{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(
        &source,
        "main():\n    let answer = 40 + 2\n    print(\"{answer}\")\n",
    )
    .expect("write fixture");

    let output = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg("--explain-backend")
        .arg("-o")
        .arg(&executable)
        .output()
        .expect("run noct build");
    assert!(
        output.status.success(),
        "automatic build failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("backend planner selected cranelift"));
    let run = Command::new(&executable).output().expect("run binary");
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout), "42");
    std::fs::remove_dir_all(dir).expect("remove fixture directory");
}

#[test]
fn llvm_selection_reports_a_missing_clang_toolchain() {
    if clang_available() {
        return;
    }
    assert!(
        std::env::var_os("CI").is_none(),
        "CI must install Clang before running LLVM backend tests"
    );

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "noctivue-llvm-missing-clang-{}-{id}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp directory");
    let source = dir.join("main.nv");
    std::fs::write(&source, "main():\n    42\n").expect("write fixture");

    let output = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg("--backend")
        .arg("llvm")
        .output()
        .expect("run noct build");
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("could not run `clang`"),
        "missing-toolchain error was not explicit: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(dir).expect("remove fixture directory");
}

#[test]
fn llvm_backend_builds_and_runs_with_native_runtime() {
    if !clang_available() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install Clang to validate LLVM CLI builds"
        );
        eprintln!("skipping LLVM CLI smoke: clang is not installed");
        return;
    }

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("noctivue-llvm-build-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp directory");
    let source = dir.join("main.nv");
    let executable = dir.join(format!("llvm-smoke{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(
        &source,
        "main():\n    let answer = 42\n    print(\"{answer}\")\n",
    )
    .expect("write fixture");

    let output = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&executable)
        .output()
        .expect("run noct build");
    assert!(
        output.status.success(),
        "LLVM build failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    let run = Command::new(&executable).output().expect("run LLVM binary");
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout), "42");
    std::fs::remove_dir_all(dir).expect("remove fixture directory");
}
