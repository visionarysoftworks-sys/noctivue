//! `noct build` end-to-end tests: compile straight-line fixtures to native
//! binaries, run them, and assert observable behavior.
//!
//! This is the Phase 3 Step-1 exit proof at the CLI level (codegen
//! acceptance without linking is covered cheaper in
//! `compiler/tests/native_smoke.rs`). Each case shells out to `cargo`
//! through `noct build`, so these are the slowest tests in the workspace
//! by design: the first case warms the shared target cache
//! (`<temp>/noctivue-target-cache` by default, overridable with
//! `NOCT_BUILD_CACHE`), later cases reuse it. Generous timeout accordingly — a cold cache compiles
//! `runtime-native` from scratch.
//!
//! Parity rule asserted here (driver entry convention): an `Int` returned
//! by `main` becomes the process exit code when it is in 0..=255; traps
//! exit 1 with a backend-identifying stderr prefix.
//!
//! ## Three-way differential cases (IMPLEMENTATION_PLAN.md Phase 3, item 1)
//!
//! `differential_three_way_*` below extend the above into a real
//! interp/VM/native differential. They live in THIS file, sharing its
//! `BUILD_LOCK`, rather than a separate test binary, to keep the expensive
//! native builds from competing for the shared Cargo dependency cache.
//! Each `noct build` now links a unique target, so separate test binaries
//! cannot race when copying the final executable. Scope is
//! deliberately the same straight-line category as the rest of this
//! file: a source needing control flow/aggregates would fail `noct
//! build` for the CORRECT reason (Step 2/3 isn't built yet), which
//! would make it a false-negative differential failure, not a real bug
//! — `native_build_rejects_control_flow_loudly_not_silently` below
//! tests that gap on purpose, as a contract check, not a differential
//! case.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Serializes cases to limit contention in the shared Cargo dependency
/// cache. It is not required for executable correctness: each build's
/// generated shim target has a unique name.
/// Poisoning is tolerated (`into_inner`): one failing case must not
/// cascade into false failures in the rest of the suite.
static BUILD_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn noct_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_noct"))
}

#[test]
fn native_list_lowering() {
    let list = build_and_run(
        "native_list",
        "main():\n    let values = [10, 20, 12]\n    let length = values.length\n    let item = values[1]\n    print(\"{length}:{item}\")\n",
    );
    assert_eq!(
        list.status.code(),
        Some(0),
        "[native_list] exit: {:?}",
        list.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&list.stdout),
        "3:20",
        "[native_list] stdout"
    );
}

#[test]
fn native_raw_byte_memory_builtins_link_and_run() {
    let source = "fn main() -> Int:\n    let data = alloc_bytes_builtin(4)\n    unsafe:\n        *data = 65\n        let resized = realloc_bytes_builtin(data, 16)\n        let value = *resized\n        free_bytes_builtin(resized)\n        print(\"{value}\")\n        return 0\n";
    let clang_available = Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());

    for backend in ["cranelift", "llvm"] {
        if backend == "llvm" && !clang_available {
            eprintln!("skipping LLVM raw byte memory build: clang is unavailable");
            continue;
        }
        let output =
            build_and_run_with_backend(&format!("raw_memory_{backend}"), source, Some(backend));
        assert_eq!(
            output.status.code(),
            Some(0),
            "[{backend}] expected successful byte memory run; stderr:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "65",
            "[{backend}] byte written before realloc should survive the resize"
        );
    }
}

#[test]
fn native_byte_buffer_grows_patches_snapshots_and_releases() {
    let source = r#"fn main() -> Int:
    let buffer = byte_buffer_new_builtin(1)
    byte_buffer_append_builtin(buffer, 65)
    byte_buffer_append_builtin(buffer, 66)
    let length = byte_buffer_len_builtin(buffer)
    let grew = byte_buffer_capacity_builtin(buffer) > 1
    let snapshot = byte_buffer_snapshot_builtin(buffer)
    let previous = byte_buffer_set_builtin(buffer, 1, 67)
    let current = byte_buffer_get_builtin(buffer, 1)
    byte_buffer_release_builtin(buffer)
    print("{length}:{grew}:{previous}:{snapshot[1]}:{current}")
    0
"#;
    let clang_available = Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());

    for backend in ["cranelift", "llvm"] {
        if backend == "llvm" && !clang_available {
            eprintln!("skipping LLVM ByteBuffer build: clang is unavailable");
            continue;
        }
        let output =
            build_and_run_with_backend(&format!("byte_buffer_{backend}"), source, Some(backend));
        assert_eq!(
            output.status.code(),
            Some(0),
            "[{backend}] expected ByteBuffer run to succeed; stderr:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "2:true:66:66:67",
            "[{backend}] ByteBuffer output"
        );
    }
}

#[test]
fn differential_byte_buffer_clone_is_deep_and_independently_released() {
    let source = r#"fn main() -> Int:
    let original = byte_buffer_new_builtin(0)
    byte_buffer_append_builtin(original, 65)
    let cloned = original.clone()
    byte_buffer_append_builtin(original, 66)
    byte_buffer_append_builtin(cloned, 67)
    let original_snapshot = byte_buffer_snapshot_builtin(original)
    let clone_snapshot = byte_buffer_snapshot_builtin(cloned)
    let clone_length = byte_buffer_len_builtin(cloned)
    print("{original_snapshot[0]}:{original_snapshot[1]}:{clone_snapshot[0]}:{clone_snapshot[1]}")
    byte_buffer_release_builtin(original)
    print(":{clone_length}")
    byte_buffer_release_builtin(cloned)
    0
"#;
    let expected = "65:66:65:67:2";
    let (run, run_vm, cranelift) = check_three_way("byte_buffer_clone", source);
    for (backend, output) in [
        ("interpreter", &run),
        ("NIR VM", &run_vm),
        ("Cranelift", &cranelift),
    ] {
        assert_eq!(output.status.code(), Some(0), "{backend} exit status");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend} clone behavior"
        );
    }

    if Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        let llvm = build_and_run_with_backend("byte_buffer_clone_llvm", source, Some("llvm"));
        assert_eq!(llvm.status.code(), Some(0), "LLVM exit status");
        assert_eq!(
            String::from_utf8_lossy(&llvm.stdout),
            expected,
            "LLVM clone behavior"
        );
    }
}

#[test]
fn differential_byte_buffer_slice_is_borrowed_and_explicitly_released() {
    let source = r#"fn main() -> Int:
    let buffer = byte_buffer_new_builtin(0)
    byte_buffer_append_builtin(buffer, 10)
    byte_buffer_append_builtin(buffer, 20)
    byte_buffer_append_builtin(buffer, 30)
    match byte_buffer_slice_builtin(buffer, 1, 2):
        Ok(view):
            let length = byte_buffer_view_len_builtin(view)
            let first = byte_buffer_view_get_builtin(view, 0)
            let last = byte_buffer_view_get_builtin(view, 1)
            print("view:{length}:{first}:{last}|")
            byte_buffer_view_release_builtin(view)
            byte_buffer_append_builtin(buffer, 40)
        Err(message): print("unexpected:{message}|")
    match byte_buffer_slice_builtin(buffer, 3, 2):
        Ok(view):
            print("unexpected-range")
            byte_buffer_view_release_builtin(view)
        Err(message): print("err:{message}|")
    print("owner:{byte_buffer_len_builtin(buffer)}")
    byte_buffer_release_builtin(buffer)
    0
"#;
    let expected = concat!(
        "view:2:20:30|",
        "err:byte_buffer_slice_builtin: range is out of bounds|",
        "owner:4"
    );
    let (run, run_vm, cranelift) = check_three_way("byte_buffer_slice", source);
    for (backend, output) in [
        ("interpreter", &run),
        ("NIR VM", &run_vm),
        ("Cranelift", &cranelift),
    ] {
        assert_eq!(output.status.code(), Some(0), "{backend} exit status");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend} slice behavior"
        );
    }

    if Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        let llvm = build_and_run_with_backend("byte_buffer_slice_llvm", source, Some("llvm"));
        assert_eq!(llvm.status.code(), Some(0), "LLVM exit status");
        assert_eq!(
            String::from_utf8_lossy(&llvm.stdout),
            expected,
            "LLVM slice behavior"
        );
    }
}

#[test]
fn differential_byte_buffer_patch_returns_errors_without_mutating_on_failure() {
    let source = r#"fn main() -> Int:
    let buffer = byte_buffer_new_builtin(1)
    byte_buffer_append_builtin(buffer, 65)
    let success: Result[UInt8, String] = byte_buffer_patch_u8_builtin(buffer, 0, 66)
    match success:
        Ok(previous): print("ok:{previous}|")
        Err(message): print("unexpected:{message}|")
    match byte_buffer_patch_u8_builtin(buffer, 4, 67):
        Ok(_): print("unexpected-bounds|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_u8_builtin(buffer, -1, 67):
        Ok(_): print("unexpected-negative-offset|")
        Err(message): print("err:{message}|")
    let current = byte_buffer_get_builtin(buffer, 0)
    print("current:{current}")
    byte_buffer_release_builtin(buffer)
    0
"#;
    let expected = concat!(
        "ok:65|",
        "err:byte_buffer_patch_u8_builtin: offset is out of bounds|",
        "err:byte_buffer_patch_u8_builtin: offset is out of range|",
        "current:66"
    );
    let (run, run_vm, cranelift) = check_three_way("byte_buffer_patch_result", source);
    for (backend, output) in [
        ("interpreter", &run),
        ("NIR VM", &run_vm),
        ("Cranelift", &cranelift),
    ] {
        assert_eq!(output.status.code(), Some(0), "{backend} exit status");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend} patch result"
        );
    }

    if Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        let llvm =
            build_and_run_with_backend("byte_buffer_patch_result_llvm", source, Some("llvm"));
        assert_eq!(llvm.status.code(), Some(0), "LLVM exit status");
        assert_eq!(
            String::from_utf8_lossy(&llvm.stdout),
            expected,
            "LLVM patch result"
        );
    }
}

#[test]
fn differential_byte_buffer_alignment_pads_and_checks_invalid_alignment() {
    let source = r#"fn main() -> Int:
    let buffer = byte_buffer_new_builtin(1)
    byte_buffer_append_builtin(buffer, 65)
    byte_buffer_append_builtin(buffer, 66)
    let padding: Result[Int, String] = byte_buffer_align_builtin(buffer, 4)
    match padding:
        Ok(count): print("padding:{count}|")
        Err(message): print("unexpected:{message}|")
    match byte_buffer_align_builtin(buffer, 0):
        Ok(_): print("unexpected-zero|")
        Err(message): print("err:{message}|")
    let length = byte_buffer_len_builtin(buffer)
    let zero = byte_buffer_get_builtin(buffer, 2)
    print("length:{length}:zero:{zero}")
    byte_buffer_release_builtin(buffer)
    0
"#;
    let expected = concat!(
        "padding:2|",
        "err:byte_buffer_align_builtin: alignment must be positive|",
        "length:4:zero:0"
    );
    let (run, run_vm, cranelift) = check_three_way("byte_buffer_align", source);
    for (backend, output) in [
        ("interpreter", &run),
        ("NIR VM", &run_vm),
        ("Cranelift", &cranelift),
    ] {
        assert_eq!(output.status.code(), Some(0), "{backend} exit status");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend} align result"
        );
    }

    if Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        let llvm = build_and_run_with_backend("byte_buffer_align_llvm", source, Some("llvm"));
        assert_eq!(llvm.status.code(), Some(0), "LLVM exit status");
        assert_eq!(
            String::from_utf8_lossy(&llvm.stdout),
            expected,
            "LLVM align result"
        );
    }
}

#[test]
fn differential_byte_buffer_typed_writes_and_patches_round_trip_endian_values() {
    let source = r#"fn main() -> Int:
    let buffer = byte_buffer_new_builtin(0)
    let wide: UInt64 = 18446744073709551615
    byte_buffer_write_u8_builtin(buffer, 200)
    byte_buffer_write_i8_builtin(buffer, -2)
    byte_buffer_write_u16_le_builtin(buffer, 4660)
    byte_buffer_write_u16_be_builtin(buffer, 4660)
    byte_buffer_write_i16_le_builtin(buffer, -2)
    byte_buffer_write_i16_be_builtin(buffer, -2)
    byte_buffer_write_u32_le_builtin(buffer, 305419896)
    byte_buffer_write_u32_be_builtin(buffer, 305419896)
    byte_buffer_write_i32_le_builtin(buffer, -2)
    byte_buffer_write_i32_be_builtin(buffer, -2)
    byte_buffer_write_u64_le_builtin(buffer, wide)
    byte_buffer_write_u64_be_builtin(buffer, wide)
    byte_buffer_write_i64_le_builtin(buffer, -2)
    byte_buffer_write_i64_be_builtin(buffer, -2)
    let length = byte_buffer_len_builtin(buffer)
    print("len:{length}|")
    match byte_buffer_patch_u8_builtin(buffer, 0, 200):
        Ok(old): print("{old}|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_i8_builtin(buffer, 1, -2):
        Ok(old): print("{old}|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_u16_le_builtin(buffer, 2, 4660):
        Ok(old): print("{old}|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_u16_be_builtin(buffer, 4, 4660):
        Ok(old): print("{old}|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_i16_le_builtin(buffer, 6, -2):
        Ok(old): print("{old}|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_i16_be_builtin(buffer, 8, -2):
        Ok(old): print("{old}|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_u32_le_builtin(buffer, 10, 305419896):
        Ok(old): print("{old}|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_u32_be_builtin(buffer, 14, 305419896):
        Ok(old): print("{old}|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_i32_le_builtin(buffer, 18, -2):
        Ok(old): print("{old}|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_i32_be_builtin(buffer, 22, -2):
        Ok(old): print("{old}|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_u64_le_builtin(buffer, 26, wide):
        Ok(old):
            if old != wide:
                print("bad-u64-le|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_u64_be_builtin(buffer, 34, wide):
        Ok(old):
            if old != wide:
                print("bad-u64-be|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_i64_le_builtin(buffer, 42, -2):
        Ok(old): print("{old}|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_i64_be_builtin(buffer, 50, -2):
        Ok(old): print("{old}|")
        Err(message): print("err:{message}|")
    match byte_buffer_patch_u32_be_builtin(buffer, 56, 1):
        Ok(_): print("unexpected-bounds|")
        Err(message): print("bounds:{message}|")
    let after = byte_buffer_len_builtin(buffer)
    print("after:{after}")
    byte_buffer_release_builtin(buffer)
    0
"#;
    let expected = concat!(
        "len:58|",
        "200|-2|4660|4660|-2|-2|",
        "305419896|305419896|-2|-2|",
        "-2|-2|",
        "bounds:byte_buffer_patch_u32_be_builtin: offset is out of bounds|",
        "after:58"
    );
    let (run, run_vm, cranelift) = check_three_way("byte_buffer_typed_codec", source);
    for (backend, output) in [
        ("interpreter", &run),
        ("NIR VM", &run_vm),
        ("Cranelift", &cranelift),
    ] {
        assert_eq!(output.status.code(), Some(0), "{backend} exit status");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend} typed ByteBuffer result"
        );
    }

    if Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        let llvm = build_and_run_with_backend("byte_buffer_typed_codec_llvm", source, Some("llvm"));
        assert_eq!(llvm.status.code(), Some(0), "LLVM exit status");
        assert_eq!(
            String::from_utf8_lossy(&llvm.stdout),
            expected,
            "LLVM typed ByteBuffer result"
        );
    }
}

#[test]
fn native_binary_file_io_runs_on_available_backends() {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "noctivue-native-binary-{}-{id}.bin",
        std::process::id()
    ));
    let path = path.to_string_lossy().replace('\\', "/");
    let invalid_path = format!("{path}.invalid");
    let source = format!(
        "main(world: World):\n    match fs_write_bytes(world, \"{path}\", [0, 127, 128, 255]):\n        Ok(_):\n            match fs_read_bytes(world, \"{path}\"):\n                Ok(bytes):\n                    print(\"{{bytes.length}}:{{bytes[0]}}:{{bytes[1]}}:{{bytes[2]}}:{{bytes[3]}}\")\n                Err(e):\n                    print(\"read:{{e}}\")\n        Err(e):\n            print(\"write:{{e}}\")\n    match fs_write_bytes(world, \"{invalid_path}\", [256]):\n        Ok(_):\n            print(\":unexpected\")\n        Err(e):\n            print(\":err:{{e}}\")\n    let present = fs_exists(world, \"{path}\")\n    let absent = fs_exists(world, \"{invalid_path}\")\n    print(\":exists:{{present}}:{{absent}}\")\n"
    );
    let clang_available = Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());

    for backend in ["cranelift", "llvm"] {
        if backend == "llvm" && !clang_available {
            eprintln!("skipping LLVM binary I/O regression: clang is unavailable");
            continue;
        }
        let output = build_and_run_with_backend(
            &format!("native_binary_io_{backend}"),
            &source,
            Some(backend),
        );
        assert_eq!(
            output.status.code(),
            Some(0),
            "[{backend}] binary I/O exit: {:?}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "4:0:127:128:255:err:fs_write_bytes: element at index 0 is not an Int in 0..=255:exists:true:false",
            "[{backend}] binary I/O output"
        );
        assert!(
            !std::path::Path::new(&invalid_path).exists(),
            "[{backend}] invalid byte list created a file"
        );
    }

    let _ = std::fs::remove_file(std::env::temp_dir().join(format!(
        "noctivue-native-binary-{}-{id}.bin",
        std::process::id()
    )));
    let _ = std::fs::remove_file(format!("{path}.invalid"));
}

#[test]
fn binary_file_io_failures_match_all_available_backends() {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "noctivue-native-binary-failure-{}-{id}.bin",
        std::process::id()
    ));
    let path = path.to_string_lossy().replace('\\', "/");
    let _ = std::fs::remove_file(&path);
    let source = format!(
        "main(world: World):\n    match fs_read_bytes(world, \"{path}\"):\n        Ok(_):\n            print(\"unexpected-read|\")\n        Err(_):\n            print(\"read-error|\")\n    match fs_write_bytes(world, \"{path}\", [0, 256]):\n        Ok(_):\n            print(\"unexpected-write\")\n        Err(message):\n            print(\"write-error:{{message}}\")\n"
    );
    let expected = concat!(
        "read-error|",
        "write-error:fs_write_bytes: element at index 1 is not an Int in 0..=255"
    );
    let (source_path, _) = write_case("binary_io_failures", &source);
    let run = run_cli("run", &source_path);
    let run_vm = run_cli("run-vm", &source_path);
    let cranelift = build_and_run("binary_io_failures", &source);
    let llvm = if Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success())
    {
        Some(build_and_run_with_backend(
            "binary_io_failures_llvm",
            &source,
            Some("llvm"),
        ))
    } else {
        None
    };
    if let Some(parent) = source_path.parent() {
        let _ = std::fs::remove_dir_all(parent);
    }
    for (backend, output) in [
        ("interpreter", &run),
        ("NIR VM", &run_vm),
        ("Cranelift", &cranelift),
    ] {
        assert_eq!(output.status.code(), Some(0), "{backend} exit status");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            expected,
            "{backend} binary I/O failure behavior"
        );
    }

    if let Some(llvm) = llvm {
        assert_eq!(llvm.status.code(), Some(0), "LLVM exit status");
        assert_eq!(
            String::from_utf8_lossy(&llvm.stdout),
            expected,
            "LLVM binary I/O failure behavior"
        );
    }
    assert!(
        !std::path::Path::new(&path).exists(),
        "failed binary I/O must not create the file"
    );
}

#[test]
fn native_build_links_multiple_source_files() {
    let _guard = BUILD_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "noctivue-native-multifile-{}-{id}",
        std::process::id()
    ));
    let support = dir.join("support");
    std::fs::create_dir_all(&support).expect("create support module directory");
    let library = support.join("math.nv");
    let entry = dir.join("main.nv");
    std::fs::write(&library, "derive add(a: Int, b: Int) -> Int:\n    a + b\n")
        .expect("write library source");
    std::fs::write(
        &entry,
        "import support::math as math\n\nmain():\n    print(\"{math.add(20, 22)}\")\n",
    )
    .expect("write entry source");
    let clang_available = Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());

    for backend in ["cranelift", "llvm"] {
        if backend == "llvm" && !clang_available {
            eprintln!("skipping LLVM multi-file native build: clang is unavailable");
            continue;
        }
        let executable = dir.join(format!("multi-{backend}{}", std::env::consts::EXE_SUFFIX));
        let build = run_with_timeout({
            let mut command = Command::new(noct_bin());
            command
                .args(["build", "--backend", backend])
                .arg(&entry)
                .arg("-o")
                .arg(&executable);
            command
        });
        assert!(
            build.status.success(),
            "[{backend}] multi-file build failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );

        let run = run_with_timeout(Command::new(&executable));
        assert_eq!(
            run.status.code(),
            Some(0),
            "[{backend}] multi-file executable failed:\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&run.stdout),
            "42",
            "[{backend}] multi-file stdout"
        );
    }

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ordered_map_and_set_preserve_iteration_order_natively() {
    let source = r#"fn main() -> Int:
    let map: OrderedMap[Int, Int] = ordered_map_new_builtin()
    ordered_map_insert_builtin(map, 2, 20)
    ordered_map_insert_builtin(map, 1, 10)
    ordered_map_insert_builtin(map, 2, 22)
    let first_key = ordered_map_key_at_builtin(map, 0)
    let first_value = ordered_map_value_at_builtin(map, 0)
    let removed = ordered_map_remove_builtin(map, 2)
    ordered_map_insert_builtin(map, 2, 23)
    let last_key = ordered_map_key_at_builtin(map, 1)

    let set: OrderedSet[Int] = ordered_set_new_builtin()
    ordered_set_insert_builtin(set, 2)
    ordered_set_insert_builtin(set, 1)
    ordered_set_remove_builtin(set, 2)
    ordered_set_insert_builtin(set, 2)
    let last_set_key = ordered_set_at_builtin(set, 1)

    print("{first_key}:{first_value}:{removed}:{last_key}:{last_set_key}")
    ordered_map_release_builtin(map)
    ordered_set_release_builtin(set)
    0
"#;
    let (run, run_vm, native) = check_three_way("ordered_collections_native", source);
    for (label, output) in [
        ("interpreter", &run),
        ("NIR VM", &run_vm),
        ("Cranelift", &native),
    ] {
        assert_eq!(
            output.status.code(),
            Some(0),
            "[{label}] ordered collections exit: {:?}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "2:22:true:2:2",
            "[{label}] ordered collection output"
        );
    }
}

#[test]
fn native_contract_extend_borrowed_struct_method() {
    let source = "contract Value:\n    value(self: &Self) -> Int\n\narchetype Point:\n    x: Int\n\nextend Point with Value:\n    value(self: &Point) -> Int:\n        self.x\n\nderive describe(point: Point) -> Int:\n    point.value()\n\nmain():\n    let point = Point { x: 41 }\n    let answer = describe(point)\n    print(\"{answer}\")\n";
    let clang_available = Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());

    for backend in ["cranelift", "llvm"] {
        if backend == "llvm" && !clang_available {
            eprintln!("skipping LLVM contract/extend regression: clang is unavailable");
            continue;
        }
        let output = build_and_run_with_backend(
            &format!("native_contract_extend_{backend}"),
            source,
            Some(backend),
        );
        assert_eq!(
            output.status.code(),
            Some(0),
            "[{backend}] contract/extend exit: {:?}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "41",
            "[{backend}] contract/extend stdout"
        );
    }
}

#[test]
fn native_mutable_reference_updates_scalar_storage() {
    let source = "fn increment(value: &mut Int32) -> Int32:\n    *value = *value + 1\n    *value\n\nmain():\n    var count: Int32 = 41\n    let result = increment(&mut count)\n    print(\"{result}:{count}\")\n";
    let clang_available = Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());

    for backend in ["cranelift", "llvm"] {
        if backend == "llvm" && !clang_available {
            eprintln!("skipping LLVM mutable-reference regression: clang is unavailable");
            continue;
        }

        let output = build_and_run_with_backend(
            &format!("native_mutable_reference_{backend}"),
            source,
            Some(backend),
        );
        assert_eq!(
            output.status.code(),
            Some(0),
            "[{backend}] mutable-reference exit: {:?}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "42:42",
            "[{backend}] mutable-reference stdout"
        );
    }
}

#[test]
fn native_non_capturing_closure_runs_on_available_backends() {
    let source = "main():\n    let callback = \\[](value: Int) => value + 1\n    let result = callback(41)\n    print(\"{result}\")\n";
    let clang_available = Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());

    for backend in ["cranelift", "llvm"] {
        if backend == "llvm" && !clang_available {
            eprintln!("skipping LLVM closure regression: clang is unavailable");
            continue;
        }
        let output =
            build_and_run_with_backend(&format!("native_closure_{backend}"), source, Some(backend));
        assert_eq!(
            output.status.code(),
            Some(0),
            "[{backend}] closure exit: {:?}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "42",
            "[{backend}] closure stdout"
        );
    }
}

#[test]
fn native_captured_closure_can_escape_and_runs_on_available_backends() {
    let source = r#"fn make_adder(base: Int) -> (Int) -> Int:
    \[base](value: Int) => base + value

main():
    let add = make_adder(40)
    print("{add(2)}")
"#;
    let (run, run_vm, native) = check_three_way("native_captured_closure", source);
    for (label, output) in [
        ("interpreter", &run),
        ("NIR VM", &run_vm),
        ("Cranelift", &native),
    ] {
        assert_eq!(
            output.status.code(),
            Some(0),
            "[{label}] captured closure exit: {:?}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "42",
            "[{label}] captured closure stdout"
        );
    }

    let clang_available = Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());
    if clang_available {
        let output =
            build_and_run_with_backend("native_captured_closure_llvm", source, Some("llvm"));
        assert_eq!(
            output.status.code(),
            Some(0),
            "[LLVM] captured closure exit: {:?}\nstderr:\n{}",
            output.status.code(),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "42",
            "[LLVM] captured closure stdout"
        );
    } else {
        eprintln!("skipping LLVM captured-closure regression: clang is unavailable");
    }
}

#[test]
fn native_mutable_statics_keep_state_across_calls() {
    let output = build_and_run(
        "native_mutable_statics",
        "static mut counter: Int = 0\n\nfn increment() -> Int:\n    counter += 1\n    counter\n\nmain():\n    print(\"{increment()}:{increment()}\")\n",
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "[native_mutable_statics] exit: {:?}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "1:2",
        "[native_mutable_statics] stdout"
    );
}

#[test]
fn native_build_rejects_rebinding_immutable_let() {
    let _guard = BUILD_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let (source, executable) = write_case(
        "immutable_let_rebinding",
        "main():\n    let value = 1\n    value = 2\n",
    );
    let build = run_with_timeout({
        let mut command = Command::new(noct_bin());
        command.arg("build").arg(&source).arg("-o").arg(&executable);
        command
    });

    assert!(
        !build.status.success(),
        "native build accepted rebinding an immutable let"
    );
    assert!(
        String::from_utf8_lossy(&build.stderr)
            .contains("cannot assign to immutable binding `value`"),
        "native build did not report the immutable binding diagnostic:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(
        !executable.exists(),
        "failed native build left an executable behind"
    );
    let _ = std::fs::remove_dir_all(source.parent().expect("temp directory"));
}

#[test]
fn managed_arc_lifetime_runs_on_available_native_backends() {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf();
    let fixture = workspace
        .join("tests")
        .join("fixtures")
        .join("managed_arc_lifetime.nv");
    let clang_available = Command::new("clang")
        .arg("--version")
        .output()
        .is_ok_and(|output| output.status.success());

    for backend in ["cranelift", "llvm"] {
        if backend == "llvm" && !clang_available {
            eprintln!("skipping LLVM native ARC regression: clang is unavailable");
            continue;
        }
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let executable = workspace.join("target").join(format!(
            "managed-arc-lifetime-{}-{id}{}",
            std::process::id(),
            std::env::consts::EXE_SUFFIX
        ));
        let build = run_with_timeout({
            let mut command = Command::new(noct_bin());
            command
                .args(["build", "--backend", backend])
                .arg(&fixture)
                .arg("-o")
                .arg(&executable);
            command
        });
        if !build.status.success() {
            let _ = std::fs::remove_file(&executable);
        }
        assert!(
            build.status.success(),
            "[{backend}] managed ARC build failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        let run = run_with_timeout(Command::new(&executable));
        let _ = std::fs::remove_file(&executable);
        assert_eq!(
            run.status.code(),
            Some(0),
            "[{backend}] managed ARC program failed:\n{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(run.stdout, b"managed-lifetime-ok\n");
    }
}

#[test]
fn defer_runs_on_native_scope_exit() {
    let workspace = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf();
    let fixture = workspace
        .join("tests")
        .join("fixtures")
        .join("defer_scope_exits.nv");
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let executable = workspace.join("target").join(format!(
        "defer-scope-exits-{}-{id}{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    ));
    let build = run_with_timeout({
        let mut command = Command::new(noct_bin());
        command
            .args(["build", "--backend", "cranelift"])
            .arg(&fixture)
            .arg("-o")
            .arg(&executable);
        command
    });
    if !build.status.success() {
        let _ = std::fs::remove_file(&executable);
    }
    assert!(
        build.status.success(),
        "native defer build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let run = run_with_timeout(Command::new(&executable));
    let _ = std::fs::remove_file(&executable);
    assert_eq!(
        run.status.code(),
        Some(0),
        "native defer program failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(run.stdout, b"bodybatailcxxz");
}

#[test]
fn default_object_output_uses_the_managed_artifact_tree() {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "noctivue-native-object-artifact-{}-{id}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp project");
    std::fs::write(dir.join("prog.nv"), "main():\n    return\n").expect("write source");

    let output = run_with_timeout({
        let mut command = Command::new(noct_bin());
        command
            .args(["build", "--emit-object", "prog.nv"])
            .current_dir(&dir);
        command
    });
    assert!(
        output.status.success(),
        "object emission failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let object = dir.join(format!(
        ".noct/artifacts/debug/host/cranelift/object/prog/prog.{}",
        if cfg!(windows) { "obj" } else { "o" }
    ));
    assert!(
        object.is_file(),
        "missing object artifact: {}",
        object.display()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn default_executable_output_uses_the_managed_artifact_tree() {
    let _guard = BUILD_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "noctivue-native-executable-artifact-{}-{id}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp project");
    std::fs::write(dir.join("prog.nv"), "main():\n    return\n").expect("write source");

    let output = run_with_timeout({
        let mut command = Command::new(noct_bin());
        command.args(["build", "prog.nv"]).current_dir(&dir);
        command
    });
    assert!(
        output.status.success(),
        "native build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let executable = dir.join(format!(
        ".noct/artifacts/debug/host/cranelift/executable/prog/prog{}",
        std::env::consts::EXE_SUFFIX
    ));
    assert!(
        executable.is_file(),
        "missing executable artifact: {}",
        executable.display()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn native_option_struct_if_none_phi() {
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .join("tests")
        .join("fixtures")
        .join("dashboard_nonui.nv");
    let source = std::fs::read_to_string(fixture).expect("read dashboard fixture");
    let (_, _, output) = check_three_way("native_dashboard_nonui", &source);
    assert_eq!(
        output.status.code(),
        Some(0),
        "[native_dashboard_nonui] expected successful run"
    );
}

/// Seconds before a case fails instead of hanging CI. Cold-cache first
/// builds compile an entire Rust crate; 300s is generous but finite.
const CASE_TIMEOUT_SECS: u64 = 300;

fn run_with_timeout(mut cmd: Command) -> Output {
    let mut child = cmd
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("failed to spawn child process");
    // Take stdin so nothing blocks on it; drop immediately.
    drop(child.stdin.take());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(std::time::Duration::from_secs(CASE_TIMEOUT_SECS)) {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => panic!("failed waiting on child: {e}"),
        Err(_) => panic!("TIMEOUT (>{CASE_TIMEOUT_SECS}s): child hung"),
    }
}

fn write_case(name: &str, source: &str) -> (PathBuf, PathBuf) {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("noctivue-native-build-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let src = dir.join(format!("{name}.nv"));
    let mut f = std::fs::File::create(&src).expect("create temp file");
    f.write_all(source.as_bytes()).expect("write temp file");
    let exe = dir.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    (src, exe)
}

/// `noct build` the source, run the produced binary, return its output.
/// Cleans up the temp dir (source + binary); the shared cargo target
/// cache is intentionally kept for the next case.
fn build_and_run(name: &str, source: &str) -> Output {
    build_and_run_with_backend(name, source, None)
}

fn build_and_run_with_backend(name: &str, source: &str, backend: Option<&str>) -> Output {
    build_and_run_with_backend_and_args(name, source, backend, &[])
}

fn build_and_run_with_args(name: &str, source: &str, args: &[&str]) -> Output {
    build_and_run_with_backend_and_args(name, source, None, args)
}

fn build_and_run_with_backend_and_args(
    name: &str,
    source: &str,
    backend: Option<&str>,
    args: &[&str],
) -> Output {
    let _guard = BUILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (src, exe) = write_case(name, source);
    let build = run_with_timeout({
        let mut c = Command::new(noct_bin());
        c.arg("build");
        if let Some(backend) = backend {
            c.args(["--backend", backend]);
        }
        c.arg(&src).arg("-o").arg(&exe);
        c
    });
    assert!(
        build.status.success(),
        "[{name}] `noct build` failed (exit {:?}):\nstdout:\n{}\nstderr:\n{}",
        build.status.code(),
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr),
    );
    assert!(
        exe.exists(),
        "[{name}] `noct build` reported success but {} is missing",
        exe.display()
    );
    let run = run_with_timeout({
        let mut command = Command::new(&exe);
        command.args(args);
        command
    });
    let _ = std::fs::remove_dir_all(src.parent().expect("temp dir"));
    run
}

#[test]
fn concurrent_native_builds_copy_their_own_unique_artifacts() {
    let (first_src, first_exe) = write_case("concurrent_first", "main():\n    print(\"first\")\n");
    let (second_src, second_exe) =
        write_case("concurrent_second", "main():\n    print(\"second\")\n");
    let mut first = Command::new(noct_bin())
        .arg("build")
        .arg(&first_src)
        .arg("-o")
        .arg(&first_exe)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn first native build");
    let mut second = Command::new(noct_bin())
        .arg("build")
        .arg(&second_src)
        .arg("-o")
        .arg(&second_exe)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn second native build");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let result = (first.wait_with_output(), second.wait_with_output());
        let _ = tx.send(result);
    });
    let (first_build, second_build) = rx
        .recv_timeout(std::time::Duration::from_secs(CASE_TIMEOUT_SECS * 2))
        .expect("concurrent native builds timed out");
    let first_build = first_build.expect("wait for first native build");
    let second_build = second_build.expect("wait for second native build");
    assert!(
        first_build.status.success(),
        "first build failed:\n{}",
        String::from_utf8_lossy(&first_build.stderr)
    );
    assert!(
        second_build.status.success(),
        "second build failed:\n{}",
        String::from_utf8_lossy(&second_build.stderr)
    );
    let first_run = run_with_timeout(Command::new(&first_exe));
    let second_run = run_with_timeout(Command::new(&second_exe));
    assert_eq!(String::from_utf8_lossy(&first_run.stdout), "first");
    assert_eq!(String::from_utf8_lossy(&second_run.stdout), "second");
    let _ = std::fs::remove_dir_all(first_src.parent().expect("first project dir"));
    let _ = std::fs::remove_dir_all(second_src.parent().expect("second project dir"));
}

#[test]
fn native_arithmetic_call_print_and_interp() {
    // Call + let-Move + string literal + ToString(Int) + concat + Print +
    // Unit main. The headline case: first native program output.
    let out = build_and_run(
        "arithmetic",
        "fn add(a: Int, b: Int) -> Int:\n    a + b\n\nmain():\n    let x = add(20, 22)\n    print(\"{x}\")\n",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "[arithmetic] exit: {:?}",
        out.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "42",
        "[arithmetic] stdout"
    );
}

#[test]
fn native_named_function_values_can_be_passed_and_called() {
    let out = build_and_run(
        "function_values",
        "fn add_one(value: Int) -> Int:\n    value + 1\n\nfn apply(callback: (Int) -> Int, value: Int) -> Int:\n    callback(value)\n\nmain():\n    let answer = apply(add_one, 41)\n    print(\"{answer}\")\n",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "[function_values] exit: {:?}\nstderr:\n{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "42");
}

#[test]
fn native_list_append_builtin_preserves_the_source_list() {
    let output = build_and_run(
        "list_append_builtin",
        "main():\n    let source: [Int] = [10, 20]\n    let extended: [Int] = list_append_builtin(source, 30)\n    print(\"{source.length}:{extended.length}:{extended[2]}\")\n",
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "native list append failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"2:3:30");
}

#[test]
fn native_unicode_string_index_is_character_based() {
    let output = build_and_run(
        "native_unicode_string_index",
        "fn char_at(value: String, index: Int) -> Char:\n    value[index]\n\nmain():\n    let selected = char_at(\"Aé🙂\", 2)\n    print(\"{selected}\")\n",
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "native Unicode string indexing failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, "🙂".as_bytes());
}

#[test]
fn freestanding_object_emits_without_runtime_imports() {
    let _guard = BUILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (src, _) = write_case(
        "freestanding_scalar",
        "fn add(a: Int, b: Int) -> Int:\n    a + b\n\nmain():\n    var i = 0\n    var total = 0\n    while i < 10:\n        total = add(total, 1)\n        i = i + 1\n",
    );
    let object = src.with_extension("o");
    let build = run_with_timeout({
        let mut command = Command::new(noct_bin());
        command
            .arg("build")
            .arg(&src)
            .arg(format!("--emit-object={}", object.display()))
            .arg("--freestanding")
            .arg("--target")
            .arg("x86_64-unknown-none");
        command
    });
    assert!(
        build.status.success(),
        "[freestanding] build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let bytes = std::fs::read(&object).expect("freestanding object should be emitted");
    assert!(!bytes.is_empty(), "object file should not be empty");
    assert!(bytes.starts_with(b"\x7fELF"), "target output should be ELF");
    assert!(bytes.len() >= 20, "ELF object header should be complete");
    assert_eq!(
        &bytes[18..20],
        &[0x3e, 0x00],
        "ELF machine should be x86_64"
    );
    assert!(
        !bytes
            .windows(b"noctivue_rt_".len())
            .any(|window| window == b"noctivue_rt_"),
        "bare-metal object must not contain Noctivue runtime symbols"
    );
    let _ = std::fs::remove_dir_all(src.parent().expect("temp dir"));
}

#[test]
fn freestanding_profile_rejects_hosted_runtime_operations() {
    let _guard = BUILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (src, _) = write_case("freestanding_print", "main():\n    print(\"hosted\")\n");
    let object = src.with_extension("o");
    let build = run_with_timeout({
        let mut command = Command::new(noct_bin());
        command
            .arg("build")
            .arg(&src)
            .arg(format!("--emit-object={}", object.display()))
            .arg("--freestanding")
            .arg("--target")
            .arg("x86_64-unknown-none");
        command
    });
    let stderr = String::from_utf8_lossy(&build.stderr);
    assert!(!build.status.success(), "hosted I/O must be rejected");
    assert!(
        stderr.contains("freestanding object profile does not support instruction"),
        "unexpected error: {stderr}"
    );
    assert!(
        !object.exists(),
        "rejected build must not leave an object file"
    );
    let _ = std::fs::remove_dir_all(src.parent().expect("temp dir"));
}

#[test]
fn native_struct_construct_and_read_fields() {
    let out = build_and_run(
        "struct_fields",
        "struct Point:\n    x: Int\n    y: Int\n\nmain():\n    let point = Point { x: 40, y: 2 }\n    let sum = point.x + point.y\n    print(\"{sum}\")\n",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "[struct_fields] exit: {:?}",
        out.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "42",
        "[struct_fields] stdout"
    );
}

#[test]
fn native_struct_field_update() {
    let out = build_and_run(
        "struct_field_update",
        "struct Point:\n    x: Int\n    y: Int\n\nmain():\n    var point = Point { x: 1, y: 2 }\n    point.x = 40\n    print(\"{point.x + point.y}\")\n",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "[struct_field_update] exit: {:?}",
        out.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "42",
        "[struct_field_update] stdout"
    );
}

#[test]
fn native_tuple_construct_and_index_fields() {
    let out = build_and_run(
        "tuple_fields",
        "main():\n    let pair = (40, 2)\n    print(\"{pair[0] + pair[1]}\")\n",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "[tuple_fields] exit: {:?}",
        out.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "42",
        "[tuple_fields] stdout"
    );
}

#[test]
fn native_list_index_traps_out_of_bounds() {
    let out = build_and_run(
        "native_list_bounds",
        "main():\n    let values = [10]\n    print(\"{values[1]}\")\n",
    );
    assert_eq!(
        out.status.code(),
        Some(1),
        "[native_list_bounds] exit: {:?}",
        out.status.code()
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("list index out of bounds"),
        "[native_list_bounds] stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn native_int_main_return_becomes_exit_status_and_flushes_stdout() {
    let out = build_and_run(
        "intmain",
        "fn main() -> Int:\n    print(\"status-ready\")\n    255\n",
    );
    assert_eq!(
        out.status.code(),
        Some(255),
        "[intmain] exit: {:?}",
        out.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "status-ready",
        "[intmain] stdout must be flushed before process exit"
    );
}

#[test]
fn llvm_int_main_return_becomes_exit_status_and_flushes_stdout() {
    let clang_available = Command::new("clang")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    if !clang_available {
        eprintln!("skipping LLVM exit-status smoke: clang is not on PATH");
        return;
    }
    let out = build_and_run_with_backend(
        "llvm_intmain",
        "fn main() -> Int:\n    print(\"status-ready\")\n    23\n",
        Some("llvm"),
    );
    assert_eq!(
        out.status.code(),
        Some(23),
        "[llvm_intmain] exit: {:?}",
        out.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "status-ready",
        "[llvm_intmain] stdout must be flushed before process exit"
    );
}

#[test]
fn llvm_explicit_exit_flushes_and_terminates() {
    let clang_available = Command::new("clang")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    if !clang_available {
        eprintln!("skipping LLVM exit smoke: clang is not on PATH");
        return;
    }
    let out = build_and_run_with_backend(
        "llvm_exit",
        "main(world: World):\n    print(\"before\")\n    exit_builtin(world, 23)\n    print(\"after\")\n",
        Some("llvm"),
    );
    assert_eq!(out.status.code(), Some(23));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "before");
}

#[test]
fn native_int_main_rejects_exit_codes_outside_os_range() {
    for (name, value) in [("intmain_high", "256"), ("intmain_negative", "-1")] {
        let out = build_and_run(
            name,
            &format!("fn main() -> Int:\n    print(\"before-invalid\")\n    {value}\n"),
        );
        assert_eq!(
            out.status.code(),
            Some(1),
            "[{name}] invalid exit status must fail"
        );
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("outside 0..=255"),
            "[{name}] missing range diagnostic: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "before-invalid",
            "[{name}] stdout must flush before status validation"
        );
    }
}

#[test]
fn differential_three_way_explicit_exit_flushes_and_stops() {
    let (run, run_vm, native) = check_three_way(
        "diff3_explicit_exit",
        "main(world: World):\n    print(\"before\")\n    exit_builtin(world, 23)\n    print(\"after\")\n",
    );
    for (label, output) in [("run", &run), ("run-vm", &run_vm), ("native", &native)] {
        assert_eq!(output.status.code(), Some(23), "[{label}] exit status");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "before",
            "[{label}] output must flush before process exit"
        );
    }
}

#[test]
fn native_explicit_exit_rejects_invalid_status_after_flushing() {
    let out = build_and_run(
        "exit_invalid",
        "main(world: World):\n    print(\"before\")\n    exit_builtin(world, 256)\n",
    );
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "before");
    assert!(String::from_utf8_lossy(&out.stderr).contains("outside 0..=255"));
}

#[test]
fn native_process_arguments_exclude_the_executable_path() {
    let out = build_and_run_with_args(
        "native_args",
        "main(world: World):\n    let args = args_builtin(world)\n    print(\"{args.length}:{args[0]}:{args[1]}\")\n",
        &["alpha", "beta"],
    );
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "2:alpha:beta");
}

#[test]
fn world_capability_is_injected_and_forwarded_across_backends() {
    let source = "shift argument_count(world: World) -> Int:\n    args_builtin(world).length\n\nshift main(world: World) -> Int:\n    argument_count(world)\n";
    let (run, run_vm, native) = check_three_way("world_capability", source);
    for (label, output) in [("run", &run), ("run-vm", &run_vm), ("native", &native)] {
        assert_eq!(output.status.code(), Some(0), "[{label}] exit status");
        assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    }
}

#[test]
fn native_division_by_zero_traps_loudly() {
    // Same trap class + exit code as `run-vm` (exit 1); stderr carries the
    // native backend's prefix, not the VM's — asserted loosely on purpose
    // (exact prefix text is a backend detail, the trap class is the contract).
    let out = build_and_run("div0", "main():\n    let q = 10 / 0\n    print(\"{q}\")\n");
    assert_eq!(
        out.status.code(),
        Some(1),
        "[div0] exit: {:?}",
        out.status.code()
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("division by zero"),
        "[div0] stderr missing trap message: {stderr}"
    );
}

/// `noct run` / `noct run-vm` — no shared state to protect (only `noct
/// build` touches the shared cargo target dir), so these skip `BUILD_LOCK`.
fn run_cli(subcommand: &str, path: &PathBuf) -> Output {
    run_with_timeout({
        let mut c = Command::new(noct_bin());
        c.arg(subcommand).arg(path);
        c
    })
}

/// Three-way differential check: `noct run` (interpreter), `noct run-vm`
/// (NIR VM), and `noct build`+run (Cranelift native) must agree on exit
/// code and stdout. Stderr is asserted per-case where relevant (trap-class
/// text), never for cross-backend equality — stderr prefixes differ by
/// backend BY DESIGN (see this file's and `differential.rs`'s header
/// comments). Returns the three `Output`s so callers can add their own
/// stderr/trap-class assertions on top.
fn check_three_way(name: &str, source: &str) -> (Output, Output, Output) {
    let (path, _exe) = write_case(name, source);
    let run = run_cli("run", &path);
    let run_vm = run_cli("run-vm", &path);
    let native = build_and_run(name, source);

    assert_eq!(
        run.status.code(),
        run_vm.status.code(),
        "[{name}] exit code differs: run={:?} run-vm={:?}\n  run stderr:\n{}\n  run-vm stderr:\n{}",
        run.status.code(),
        run_vm.status.code(),
        String::from_utf8_lossy(&run.stderr),
        String::from_utf8_lossy(&run_vm.stderr),
    );
    assert_eq!(
        run.status.code(),
        native.status.code(),
        "[{name}] exit code differs: run={:?} native={:?}\n  run stderr:\n{}\n  native stderr:\n{}",
        run.status.code(),
        native.status.code(),
        String::from_utf8_lossy(&run.stderr),
        String::from_utf8_lossy(&native.stderr),
    );
    assert_eq!(
        run.stdout,
        run_vm.stdout,
        "[{name}] stdout differs: run vs run-vm\n  run:\n{}\n  run-vm:\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run_vm.stdout),
    );
    assert_eq!(
        run.stdout,
        native.stdout,
        "[{name}] stdout differs: run vs native\n  run:\n{}\n  native:\n{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&native.stdout),
    );

    let _ = std::fs::remove_file(&path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }

    (run, run_vm, native)
}

#[test]
fn differential_three_way_arithmetic_call_print() {
    check_three_way(
        "diff3_arithmetic",
        "fn add(a: Int, b: Int) -> Int:\n    a + b\n\nmain():\n    let x = add(20, 22)\n    print(\"{x}\")\n",
    );
}

#[test]
fn differential_three_way_compound_assignment() {
    let (run, _, _) = check_three_way(
        "diff3_compound_assignment",
        "main():\n    var count = 20\n    count += 5\n    count -= 3\n    count *= 2\n    count /= 4\n    count %= 7\n    var greeting = \"Noct\"\n    greeting += \"ivue\"\n    print(\"{count}:{greeting}\")\n",
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "4:Noctivue",
        "compound assignment output"
    );
}

#[test]
fn differential_three_way_int_overflow_and_assert() {
    let (run, _, _) = check_three_way(
        "diff3_int_overflow_assert",
        "main():\n    let product = 9223372036854775807 * 4\n    assert(product == -4, \"Int should wrap to 64 bits\")\n    print(\"{product}\")\n",
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "-4",
        "Int overflow and assert output"
    );
}

#[test]
fn differential_three_way_failed_assert_traps() {
    let (run, run_vm, native) = check_three_way(
        "diff3_assert_failure",
        "main():\n    assert(false, \"expected assertion failure\")\n    print(\"continued\")\n",
    );
    for (backend, output) in [
        ("interpreter", &run),
        ("NIR VM", &run_vm),
        ("native", &native),
    ] {
        assert!(
            !output.status.success(),
            "{backend} continued after a failed assertion"
        );
        assert!(
            output.stdout.is_empty(),
            "{backend} printed after a failed assertion: {}",
            String::from_utf8_lossy(&output.stdout)
        );
    }
}

#[test]
fn differential_three_way_else_if_selects_only_the_matched_branch() {
    let (run, _, _) = check_three_way(
        "diff3_else_if",
        "main():\n    var selected = 0\n    if false:\n        selected = 1\n    else if true:\n        selected = 2\n    else:\n        selected = 3\n    print(\"{selected}\")\n",
    );
    assert_eq!(
        run.stdout, b"2",
        "else-if branch fell through into the final else"
    );
}

#[test]
fn differential_three_way_bare_identifier_binds_but_unit_variant_uses_parens() {
    let (run, _, _) = check_three_way(
        "diff3_unit_variant_pattern",
        "enum State:\n    Cleared\n    Pending\n\nfn bare_is_catchall(state: State) -> Bool:\n    match state:\n        Cleared: true\n        Pending(): false\n\nfn explicit_is_cleared(state: State) -> Bool:\n    match state:\n        Cleared(): true\n        Pending(): false\n\nmain():\n    print(\"{bare_is_catchall(Pending)} {explicit_is_cleared(Pending)}\")\n",
    );
    assert_eq!(
        run.stdout, b"true false",
        "bare identifiers must bind; unit variants require explicit parentheses"
    );
}

#[test]
fn differential_three_way_const_forward_references() {
    let (run, run_vm, native) = check_three_way(
        "diff3_const_forward",
        "const DOUBLE: Int = BASE * 2\nconst BASE: Int = 6\n\nfn read_double() -> Int:\n    DOUBLE\n\nmain():\n    let value = read_double()\n    print(\"{value}\")\n",
    );
    for (backend, output) in [("run", &run), ("run-vm", &run_vm), ("native", &native)] {
        assert!(
            output.status.success(),
            "[{backend}] const forward reference failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "12",
            "[{backend}] const value mismatch"
        );
    }
}

#[test]
fn differential_three_way_int_main_return_is_exit_status() {
    let (run, run_vm, native) = check_three_way(
        "diff3_intmain",
        "fn main() -> Int:\n    print(\"status-ready\")\n    23\n",
    );
    for (label, output) in [("run", &run), ("run-vm", &run_vm), ("native", &native)] {
        assert_eq!(
            output.status.code(),
            Some(23),
            "[{label}] expected main return value to become exit code"
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "status-ready",
            "[{label}] stdout must flush before process exit"
        );
    }
}

#[test]
fn differential_three_way_division_by_zero_trap_class() {
    let (run, run_vm, native) = check_three_way(
        "diff3_div0",
        "main():\n    let q = 10 / 0\n    print(\"{q}\")\n",
    );
    assert_eq!(run.status.code(), Some(1), "[diff3_div0] expected exit 1");
    for (label, out) in [("run", &run), ("run-vm", &run_vm), ("native", &native)] {
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("division by zero"),
            "[diff3_div0] {label} stderr missing trap message: {stderr}"
        );
    }
}

#[test]
fn differential_three_way_signed_division_overflow_wraps() {
    let (run, run_vm, native) = check_three_way(
        "diff3_div_overflow",
        "main():\n    let min = -9223372036854775807 - 1\n    let quotient = min / -1\n    print(\"{quotient}\")\n",
    );
    for (label, output) in [("run", &run), ("run-vm", &run_vm), ("native", &native)] {
        assert_eq!(output.status.code(), Some(0), "[{label}] exit status");
        assert_eq!(
            String::from_utf8_lossy(&output.stdout),
            "-9223372036854775808",
            "[{label}] signed division overflow must wrap"
        );
    }
}

#[test]
fn native_build_supports_if_else_now() {
    // Was the Step-1 contract check ("if is rejected"); `if`/`else` moved
    // INTO scope with Step 2 (Branch/CondBranch/Phi). Keep this as a
    // positive regression instead of deleting it outright — a future
    // change that silently breaks control-flow codegen should fail a
    // named test, not just the differential suite.
    let out = build_and_run(
        "step2_if",
        "main():\n    let x = 5\n    if x > 3:\n        print(\"big\")\n    else:\n        print(\"small\")\n    print(\"done\")\n",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "[step2_if] exit: {:?}",
        out.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "bigdone",
        "[step2_if] stdout"
    );
}

#[test]
fn native_build_matches_option_arm_and_payload() {
    let out = build_and_run(
        "native_option",
        "main():\n    let value: Option<Int> = Some(42)\n    match value:\n        Some(n): print(\"{n}\")\n        None(): print(\"none\")\n",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "[native_option] exit: {:?}",
        out.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "42",
        "[native_option] stdout"
    );

    let none = build_and_run(
        "native_none",
        "main():\n    let value: Option<Int> = None\n    match value:\n        Some(n): print(\"{n}\")\n        None(): print(\"none\")\n",
    );
    assert_eq!(
        none.status.code(),
        Some(0),
        "[native_none] exit: {:?}",
        none.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&none.stdout),
        "none",
        "[native_none] stdout"
    );
}

#[test]
fn native_build_returns_result_from_branch_expression() {
    let output = build_and_run(
        "native_result_branch",
        "fn choose(flag: Bool) -> Result<Int, String>:\n    if flag:\n        return Ok(42)\n    else:\n        return Err(\"failed\")\n\nfn main():\n    match choose(true):\n        Ok(value): print(\"{value}\")\n        Err(_): print(\"error\")\n",
    );
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "42");
}

#[test]
fn native_build_returns_nested_result_option_from_branches() {
    let output = build_and_run(
        "native_nested_result_option",
        "fn choose(status: Int32) -> Result<Option<Int>, String>:\n    if status == 0:\n        return Ok(Some(42))\n    else:\n        if status == 1:\n            return Ok(None)\n        else:\n            return Err(\"failed\")\n\nfn main():\n    let value = choose(1)\n",
    );
    assert!(
        output.status.success(),
        "nested Result<Option> executable failed: {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn native_build_matches_tagged_enum() {
    let out = build_and_run(
        "native_enum",
        "enum Direction:\n    North\n    South\n\nmain():\n    let direction = South\n    match direction:\n        North(): print(\"north\")\n        South(): print(\"south\")\n",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "[native_enum] exit: {:?}",
        out.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "south",
        "[native_enum] stdout"
    );
}

#[test]
fn native_build_constructs_and_matches_enum_payloads() {
    let out = build_and_run(
        "enum_payload",
        "enum Message:\n    Count(Int)\n    Empty\n\nmain():\n    let message = Count(42)\n    match message:\n        Count(value): print(\"{value}\")\n        Empty(): print(\"empty\")\n",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "[enum_payload] exit: {:?}",
        out.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "42",
        "[enum_payload] stdout"
    );
}

#[test]
fn native_c_ffi_strlen_round_trip() {
    let out = build_and_run(
        "native_ffi_strlen",
        "extern \"C\" fn noctivue_rt_string_to_cstr(value: String) -> Ptr<Char>\nextern \"C\" fn strlen(value: Ptr<Char>) -> Int\n\nmain():\n    unsafe:\n        let cstr = noctivue_rt_string_to_cstr(\"native ffi\")\n        let length = strlen(cstr)\n        print(\"{length}\")\n",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "[native_ffi_strlen] exit: {:?}; stderr: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "10",
        "[native_ffi_strlen] stdout"
    );
}

#[test]
fn native_build_links_library_declared_by_source_attribute() {
    #[cfg(target_os = "windows")]
    let (source, expected): (&str, Option<&str>) = (
        "#[link(name = \"kernel32\")]\nextern \"C\" fn GetCurrentProcessId() -> UInt32\n\nfn main():\n    unsafe:\n        print(\"{GetCurrentProcessId()}\")\n",
        None,
    );
    #[cfg(not(target_os = "windows"))]
    let (source, expected): (&str, Option<&str>) = (
        "#[link(name = \"m\")]\nextern \"C\" fn fabs(value: Float) -> Float\n\nfn main():\n    unsafe:\n        print(\"{fabs(-3.5)}\")\n",
        Some("3.5"),
    );
    let out = build_and_run("native_link_attribute", source);
    assert_eq!(
        out.status.code(),
        Some(0),
        "[native_link_attribute] exit: {:?}; stderr: {}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    if let Some(expected) = expected {
        assert_eq!(stdout, expected, "[native_link_attribute] stdout");
    } else {
        assert!(
            stdout
                .trim()
                .parse::<u32>()
                .map(|pid| pid > 0)
                .unwrap_or(false),
            "[native_link_attribute] expected a process ID, found {stdout:?}"
        );
    }
}

#[test]
fn native_link_attributes_are_not_dropped_by_object_or_wasm_emission() {
    let (source, _) = write_case(
        "native_link_attribute_artifacts",
        "#[link(name = \"m\")]\nextern \"C\" fn fabs(value: Float) -> Float\n\nfn main():\n    unsafe:\n        print(\"{fabs(-3.5)}\")\n",
    );
    for (flag, extension) in [("--emit-object=", "o"), ("--emit-wasm=", "wasm")] {
        let output_path = source.with_extension(extension);
        let output = run_with_timeout({
            let mut command = Command::new(noct_bin());
            command
                .arg("build")
                .arg(&source)
                .arg(format!("{flag}{}", output_path.display()));
            command
        });
        assert!(
            !output.status.success(),
            "link metadata must not be silently lost for {flag}"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("source `#[link]` attributes require a final native executable link"),
            "unexpected diagnostic for {flag}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !output_path.exists(),
            "unsupported output should not leave a partial artifact"
        );
    }
    let _ = std::fs::remove_dir_all(source.parent().expect("test source directory"));
}

// ── Step 2: control-flow build-and-run, mirroring differential.rs's
// exact fixture sources so any VM/native behavioral gap shows as a
// stdout diff, not an "are these fixtures actually equivalent" question.

#[test]
fn native_while_loop() {
    let out = build_and_run(
        "step2_while",
        "main():\n    var i = 0\n    while i < 3:\n        print(\"{i}\")\n        i = i + 1\n    print(\"done\")\n",
    );
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "012done");
}

#[test]
fn native_for_list_iteration() {
    let out = build_and_run(
        "native_for_list",
        "main():\n    for n in [10, 20, 30]:\n        print(\"{n}\")\n",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "[native_for_list] exit: {:?}",
        out.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "102030",
        "[native_for_list] stdout"
    );
}

#[test]
fn native_for_range_iteration() {
    let out = build_and_run(
        "native_for_range",
        "main():\n    for n in 1..=3:\n        print(\"{n}\")\n    for n in 0..3:\n        print(\"{n}\")\n    for n in 3..1:\n        print(\"x\")\n    for n in 0..4:\n        if n == 1:\n            continue\n        if n == 3:\n            break\n        print(\"{n}\")\n",
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "[native_for_range] exit: {:?}",
        out.status.code()
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "12301202",
        "[native_for_range] stdout"
    );
}

#[test]
fn native_break_while() {
    // break-in-while exercises Branch-to-exit + merge Phis with no list
    // ops involved (unlike break-in-for, which needs Step 3).
    let out = build_and_run(
        "step2_break_while",
        "main():\n    var i = 0\n    while true:\n        print(\"{i}\")\n        i = i + 1\n        if i >= 3:\n            break\n    print(\"done\")\n",
    );
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "012done");
}

#[test]
fn native_continue_while() {
    // continue-in-while exercises the back-edge jump + loop-header Phis.
    let out = build_and_run(
        "step2_continue_while",
        "main():\n    var i = 0\n    while i < 3:\n        i = i + 1\n        if i == 2:\n            continue\n        print(\"{i}\")\n    print(\"done\")\n",
    );
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "13done");
}

#[test]
fn native_int_match() {
    let out = build_and_run(
        "step2_match",
        "main():\n    let x = 2\n    match x:\n        1: print(\"one\")\n        2: print(\"two\")\n        _: print(\"other\")\n    print(\"after\")\n",
    );
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "twoafter");
}

#[test]
fn differential_three_way_while_loop() {
    check_three_way(
        "diff3_while",
        "main():\n    var i = 0\n    while i < 3:\n        print(\"{i}\")\n        i = i + 1\n    print(\"done\")\n",
    );
}

#[test]
fn differential_three_way_while_loop_with_break() {
    check_three_way(
        "diff3_while_break",
        "main():\n    var i = 0\n    while true:\n        print(\"{i}\")\n        i = i + 1\n        if i >= 3:\n            break\n    print(\"done\")\n",
    );
}

// ── Phase 5/M4 host-IO parity (three-way: run / run-vm / native) ──────
// Scalar-shaped builtins lower on all three paths and must agree on
// exit code + stdout (stderr prefixes differ by backend BY DESIGN —
// asserted loosely per-case, never for cross-backend equality).
// Aggregate-returning builtins (db_*, fs_read/write, env_get, …) are
// VM-only: `noct build` fails LOUDLY naming the instruction (pinned by
// `native_build_rejects_vm_only_hostio_loudly` below), never silently.
// Deeper run/run-vm coverage (DB CRUD, HTTP round trips with real
// servers, dotenv) lives in `tests/parity_hostio.rs`, which never
// calls `noct build` and therefore needs no `BUILD_LOCK`.

#[test]
fn differential_three_way_sleep_ok() {
    let (_run, _run_vm, native) = check_three_way(
        "diff3_sleep_ok",
        "fn main(world: World):\n    sleep_builtin(world, 0)\n    sleep_builtin(world, 5)\n    print(\"slept\")\n",
    );
    assert_eq!(native.status.code(), Some(0), "[diff3_sleep_ok] exit");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "slept",
        "[diff3_sleep_ok] stdout"
    );
}

#[test]
fn differential_three_way_sleep_negative_traps() {
    // Negative sleep traps on every path (exit 1, no stdout); the
    // message core (`non-negative`) is shared, the prefix is per
    // backend (`error: [E1002] panic:` / `VM error:` / `noctivue:`).
    let (run, run_vm, native) = check_three_way(
        "diff3_sleep_neg",
        "fn main(world: World):\n    sleep_builtin(world, 0 - 1)\n    print(\"unreached\")\n",
    );
    assert_eq!(run.status.code(), Some(1), "[diff3_sleep_neg] run exit");
    for (label, out) in [("run", &run), ("run-vm", &run_vm), ("native", &native)] {
        assert!(
            out.stdout.is_empty(),
            "[diff3_sleep_neg] {label} stdout must be empty"
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("non-negative"),
            "[diff3_sleep_neg] {label} stderr must name the contract: {stderr}"
        );
    }
}

#[test]
fn differential_three_way_fs_exists() {
    let (_run, _run_vm, native) = check_three_way(
        "diff3_fs_exists",
        "fn main(world: World):\n    let here = fs_exists(world, \"definitely-not-here-xyz\")\n    print(\"{here}\")\n",
    );
    assert_eq!(native.status.code(), Some(0), "[diff3_fs_exists] exit");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "false",
        "[diff3_fs_exists] stdout"
    );
}

#[test]
fn differential_three_way_io_writes() {
    let (_run, _run_vm, native) = check_three_way(
        "diff3_io_writes",
        "fn main(world: World):\n    io_write(world, \"ab\")\n    io_writeln(world, \"cd\")\n",
    );
    assert_eq!(native.status.code(), Some(0), "[diff3_io_writes] exit");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "abcd\n",
        "[diff3_io_writes] stdout"
    );
}

#[test]
fn differential_three_way_env_set() {
    // `env_set` mutates the binary's own process env (unobservable to
    // the harness); the parity contract is "lowers and runs cleanly on
    // all three paths" — semantic round-trips are pinned run/run-vm in
    // `parity_hostio.rs`, where `env_get` (Option-shaped, VM-only) runs.
    let (_run, _run_vm, native) = check_three_way(
        "diff3_env_set",
        "fn main(world: World):\n    env_set_builtin(world, \"NOCTIVUE_DIFF3_MARKER\", \"1\")\n    print(\"set-ok\")\n",
    );
    assert_eq!(native.status.code(), Some(0), "[diff3_env_set] exit");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "set-ok",
        "[diff3_env_set] stdout"
    );
}

#[test]
fn differential_three_way_log_emit() {
    let (run, run_vm, native) = check_three_way(
        "diff3_log_emit",
        "fn main(world: World):\n    log_emit_builtin(world, \"info\", \"hello-log\")\n    log_emit_builtin(world, \"warn\", \"careful\")\n    print(\"logged\")\n",
    );
    assert_eq!(run.status.code(), Some(0), "[diff3_log_emit] exit");
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "logged",
        "[diff3_log_emit] stdout"
    );
    for (label, out) in [("run", &run), ("run-vm", &run_vm), ("native", &native)] {
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            stderr.contains("[INFO] hello-log"),
            "[diff3_log_emit] {label}: {stderr}"
        );
        assert!(
            stderr.contains("[WARN] careful"),
            "[diff3_log_emit] {label}: {stderr}"
        );
    }
}

#[test]
fn differential_three_way_http_register_shutdown() {
    // Register + shutdown are unconditionally `Unit` (unknown handles
    // are ignored, never errors) — identical on all three paths.
    let (_run, _run_vm, native) = check_three_way(
        "diff3_http_reg_shutdown",
        "fn main(world: World):\n    http_server_register_route(world, 1, \"GET\", \"/hi\", \"h\")\n    http_server_shutdown(world, 1)\n    print(\"routes-ok\")\n",
    );
    assert_eq!(
        native.status.code(),
        Some(0),
        "[diff3_http_reg_shutdown] exit"
    );
    assert_eq!(
        String::from_utf8_lossy(&native.stdout),
        "routes-ok",
        "[diff3_http_reg_shutdown] stdout"
    );
}

#[test]
fn native_build_rejects_vm_only_hostio_loudly() {
    // VM-only builtins (aggregate Result/Option/List returns, plus
    // `serve_loop`'s program-code callbacks) have no native value
    // representation yet (Step 3 boundary): `noct build` must fail
    // LOUDLY naming the function and the unsupported instruction —
    // never silently miscompile, hang, or drop the call. Each case is
    // well-typed (a type error would fail earlier with E0200, which
    // this assertion would NOT match), and each fails before cargo
    // link, so the whole table runs in milliseconds.
    let _guard = BUILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let cases: &[(&str, &str, &str)] = &[
        // NOTE: `http_send` takes a headers list (`[]`), and list
        // literals (`struct_new`) are Step 3 territory — so today this
        // case fails on `struct_new`, not `http_send`. The empty
        // `instr` means "any clean UnsupportedInstr rejection"; once
        // Step 3 lands, pin this back to `http_send`.
        (
            "hostio_nohttp_send",
            "fn main(world: World):\n    http_send_builtin(world, \"GET\", \"http://127.0.0.1:9/\", [], \"\")\n",
            "",
        ),
        (
            "hostio_nolisten",
            "fn main(world: World):\n    http_server_listen(world, 0)\n",
            "http_server_listen",
        ),
        (
            "hostio_noserve",
            "fn main(world: World):\n    http_server_serve_loop(world, 1)\n",
            "http_server_serve_loop",
        ),
        (
            "hostio_nodb_open",
            "fn main(world: World):\n    db_open_builtin(world, \":memory:\")\n",
            "db_open",
        ),
        (
            "hostio_nodb_exec",
            "fn main(world: World):\n    db_exec_builtin(world, 1, \"SELECT 1\", \"[]\")\n",
            "db_exec",
        ),
        (
            "hostio_nodb_query",
            "fn main(world: World):\n    db_query_builtin(world, 1, \"SELECT 1\", \"[]\")\n",
            "db_query",
        ),
        (
            "hostio_nodb_close",
            "fn main(world: World):\n    db_close_builtin(world, 1)\n",
            "db_close",
        ),
        (
            "hostio_nofs_read",
            "fn main(world: World):\n    fs_read_text(world, \"x\")\n",
            "fs_read",
        ),
        (
            "hostio_nofs_write",
            "fn main(world: World):\n    fs_write_text(world, \"x\", \"y\")\n",
            "fs_write",
        ),
        (
            "hostio_nofs_list_dir",
            "fn main(world: World):\n    fs_list_dir_builtin(world, \"x\")\n",
            "fs_list_dir",
        ),
        (
            "hostio_nofs_mtime",
            "fn main(world: World):\n    fs_modified_millis_builtin(world, \"x\")\n",
            "fs_modified_millis",
        ),
        (
            "hostio_noenv_get",
            "fn main(world: World):\n    env_get_builtin(world, \"x\")\n",
            "env_get",
        ),
        (
            "hostio_noconfig",
            "fn main(world: World):\n    config_get_builtin(world, \"x\", \"y\")\n",
            "config_get",
        ),
        (
            "hostio_nodotenv",
            "fn main(world: World):\n    dotenv_load_builtin(world, \"x\")\n",
            "dotenv_load",
        ),
    ];
    for (name, source, instr) in cases {
        let (src, exe) = write_case(name, source);
        let build = run_with_timeout({
            let mut c = Command::new(noct_bin());
            c.arg("build").arg(&src).arg("-o").arg(&exe);
            c
        });
        let _ = std::fs::remove_dir_all(src.parent().expect("temp dir"));
        assert_eq!(
            build.status.code(),
            Some(1),
            "[{name}] `noct build` must fail loudly (exit 1), not silently succeed"
        );
        let stderr = String::from_utf8_lossy(&build.stderr);
        assert!(
            stderr.contains("does not yet lower") && stderr.contains("main"),
            "[{name}] stderr must be a clean unsupported-instruction rejection naming the owning function: {stderr}"
        );
        if !instr.is_empty() {
            assert!(
                stderr.contains(instr),
                "[{name}] stderr must name the unsupported instruction `{instr}`: {stderr}"
            );
        }
    }
}

#[test]
fn native_backend_errors_render_their_source_location() {
    let _guard = BUILD_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let source = "fn main():\n    let base = 40\n    let callback = \\[base](value: Int) => base + value\n    let result = callback(2)\n";
    let (src, exe) = write_case("located_backend_error", source);
    let build = run_with_timeout({
        let mut command = Command::new(noct_bin());
        command
            .arg("build")
            .arg(&src)
            .arg("--backend")
            .arg("cranelift")
            .arg("-o")
            .arg(&exe);
        command
    });
    let stderr = String::from_utf8_lossy(&build.stderr);
    let _ = std::fs::remove_dir_all(src.parent().expect("temporary case directory"));

    assert_eq!(build.status.code(), Some(1), "stderr:\n{stderr}");
    assert!(
        stderr.contains(":3:20"),
        "backend diagnostic should identify the closure source line: {stderr}"
    );
    assert!(
        stderr.contains("closure_new") || stderr.contains("capturing closure"),
        "backend diagnostic should identify the unsupported closure: {stderr}"
    );
}

#[test]
fn hostio_tasks_refused_on_vm_and_native() {
    // The task family stays loud on both non-interp paths (the
    // interpreter is the only task-capable backend): `run-vm` and
    // `build` refuse with the same "async runtime" contract text.
    // (`noct run` succeeds — pinned run-side by `tests/tasks.rs` and
    // `parity_hostio.rs`.)
    let source = "task w():\n    1\nfn main():\n    await w()\n";
    let (path, _exe) = write_case("hostio_task_vm", source);
    let run_vm = run_cli("run-vm", &path);
    assert_eq!(run_vm.status.code(), Some(1), "[hostio_task] run-vm exit");
    assert!(
        String::from_utf8_lossy(&run_vm.stderr).contains("requires the async runtime"),
        "[hostio_task] run-vm stderr: {}",
        String::from_utf8_lossy(&run_vm.stderr),
    );
    let _guard = BUILD_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (src2, exe) = write_case("hostio_task_build", source);
    let build = run_with_timeout({
        let mut c = Command::new(noct_bin());
        c.arg("build").arg(&src2).arg("-o").arg(&exe);
        c
    });
    let _ = std::fs::remove_file(&path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
    let _ = std::fs::remove_dir_all(src2.parent().expect("temp dir"));
    assert_eq!(build.status.code(), Some(1), "[hostio_task] build exit");
    let stderr = String::from_utf8_lossy(&build.stderr);
    assert!(
        stderr.contains("requires the async runtime") && stderr.contains("does not support tasks"),
        "[hostio_task] build stderr: {stderr}"
    );
}
