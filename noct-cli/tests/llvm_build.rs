use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);
static BUILD_LOCK: Mutex<()> = Mutex::new(());

fn clang_available() -> bool {
    Command::new("clang")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

#[test]
fn automatic_development_build_explains_its_cranelift_choice() {
    let _build_lock = BUILD_LOCK.lock().expect("lock native build fixture");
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
    let _build_lock = BUILD_LOCK.lock().expect("lock native build fixture");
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

#[test]
fn compares_native_and_vm_backends_for_aggregates() {
    let _build_lock = BUILD_LOCK.lock().expect("lock native build fixture");
    let has_clang = clang_available();
    assert!(
        has_clang || std::env::var_os("CI").is_none(),
        "CI must install Clang to validate LLVM aggregate lowering"
    );

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("noctivue-llvm-struct-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp directory");
    let source = dir.join("main.nv");
    let executable = dir.join(format!("llvm-struct{}", std::env::consts::EXE_SUFFIX));
    let cranelift_executable = dir.join(format!(
        "cranelift-aggregate{}",
        std::env::consts::EXE_SUFFIX
    ));
    std::fs::write(
        &source,
        "struct Point:\n    x: Int\n    y: Int\n\nmain():\n    var point = Point { x: 1, y: 2 }\n    point.x = 40\n    let pair = (10, 20)\n    let values = [pair[0], pair[1]]\n    let text = \"hi\"\n    print(\"{point.x + point.y + pair[0] + pair[1] + values.length + values[1] + text.length}\")\n",
    )
    .expect("write fixture");

    if has_clang {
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
            "LLVM aggregate build failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
    } else {
        eprintln!("skipping LLVM aggregate executable comparison: clang is not installed");
    }
    let cranelift_build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg("--backend")
        .arg("cranelift")
        .arg("-o")
        .arg(&cranelift_executable)
        .output()
        .expect("run Cranelift build");
    assert!(
        cranelift_build.status.success(),
        "Cranelift aggregate build failed:\n{}",
        String::from_utf8_lossy(&cranelift_build.stderr)
    );

    let source_path = source.to_string_lossy();
    let interpreted = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("run")
        .arg(source_path.as_ref())
        .output()
        .expect("run interpreter fixture");
    let vm = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("run-vm")
        .arg(source_path.as_ref())
        .output()
        .expect("run VM fixture");
    let cranelift_run = Command::new(&cranelift_executable)
        .output()
        .expect("run Cranelift binary");
    assert_eq!(interpreted.status.code(), vm.status.code());
    assert_eq!(interpreted.stdout, vm.stdout);
    assert_eq!(cranelift_run.status.code(), interpreted.status.code());
    assert_eq!(cranelift_run.stdout, interpreted.stdout);
    if has_clang {
        let run = Command::new(&executable).output().expect("run LLVM binary");
        assert_eq!(run.status.code(), interpreted.status.code());
        assert_eq!(run.stdout, interpreted.stdout);
        assert!(run.status.success());
        assert_eq!(String::from_utf8_lossy(&run.stdout), "96");
    }
    std::fs::remove_dir_all(dir).expect("remove fixture directory");
}

#[test]
fn compares_native_and_vm_backends_for_enums_options_and_results() {
    let _build_lock = BUILD_LOCK.lock().expect("lock native build fixture");
    let has_clang = clang_available();
    assert!(
        has_clang || std::env::var_os("CI").is_none(),
        "CI must install Clang to validate LLVM enum and fallible-value lowering"
    );

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("noctivue-llvm-enums-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp directory");
    let source = dir.join("main.nv");
    let llvm_executable = dir.join(format!("llvm-enums{}", std::env::consts::EXE_SUFFIX));
    let cranelift_executable = dir.join(format!("cranelift-enums{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(
        &source,
        r#"enum Shape:
    Rectangle(Float, Int)
    Empty

fn rectangle() -> Shape:
    Rectangle(2.5, 4)

fn good() -> Result<Float, String>:
    Ok(2.5)

fn bad() -> Result<Float, String>:
    Err("bad")

fn optional(value: Int) -> Option<Int>:
    if value > 0:
        Some(value)
    else:
        None

fn optional_plus(value: Int) -> Option<Int>:
    let unwrapped = optional(value)?
    Some(unwrapped + 1)

fn result(value: Int) -> Result<Int, String>:
    if value > 0:
        Ok(value)
    else:
        Err("bad")

fn result_plus(value: Int) -> Result<Int, String>:
    let unwrapped = result(value)?
    Ok(unwrapped + 1)

main():
    let shape = rectangle()
    match shape:
        Rectangle(radius, count): print("{radius}{count}")
        Empty: print("empty")
    let present = Some(1.5) ?? 0.5
    let absent = None ?? 3.5
    print("{present}{absent}")
    let good_result = good()
    let bad_result = bad()
    match good_result:
        Ok(value): print("{value}")
        Err(message): print(message)
    match bad_result:
        Ok(value): print("{value}")
        Err(message): print(message)
    match optional_plus(2):
        Some(value): print("{value}")
        None: print("none")
    match optional_plus(0):
        Some(value): print("{value}")
        None: print("none")
    match result_plus(2):
        Ok(value): print("{value}")
        Err(message): print(message)
    match result_plus(0):
        Ok(value): print("{value}")
        Err(message): print(message)
"#,
    )
    .expect("write fixture");

    let source_path = source.to_string_lossy();
    let interpreted = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("run")
        .arg(source_path.as_ref())
        .output()
        .expect("run interpreter fixture");
    let vm = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("run-vm")
        .arg(source_path.as_ref())
        .output()
        .expect("run VM fixture");
    let cranelift_build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg("--backend")
        .arg("cranelift")
        .arg("-o")
        .arg(&cranelift_executable)
        .output()
        .expect("build Cranelift fixture");
    assert!(
        cranelift_build.status.success(),
        "Cranelift build failed:\n{}",
        String::from_utf8_lossy(&cranelift_build.stderr)
    );
    let cranelift_run = Command::new(&cranelift_executable)
        .output()
        .expect("run Cranelift fixture");

    assert!(interpreted.status.success());
    assert_eq!(interpreted.status.code(), vm.status.code());
    assert_eq!(interpreted.stdout, vm.stdout);
    assert_eq!(cranelift_run.status.code(), interpreted.status.code());
    assert_eq!(cranelift_run.stdout, interpreted.stdout);

    if has_clang {
        let llvm_build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
            .arg("build")
            .arg(&source)
            .arg("--backend")
            .arg("llvm")
            .arg("-o")
            .arg(&llvm_executable)
            .output()
            .expect("build LLVM fixture");
        assert!(
            llvm_build.status.success(),
            "LLVM build failed:\n{}",
            String::from_utf8_lossy(&llvm_build.stderr)
        );
        let llvm_run = Command::new(&llvm_executable)
            .output()
            .expect("run LLVM fixture");
        assert_eq!(llvm_run.status.code(), interpreted.status.code());
        assert_eq!(llvm_run.stdout, interpreted.stdout);
    }

    assert_eq!(
        String::from_utf8_lossy(&interpreted.stdout),
        "2.541.53.52.5bad3none3bad"
    );
    std::fs::remove_dir_all(dir).expect("remove fixture directory");
}
