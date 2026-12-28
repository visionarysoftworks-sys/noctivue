use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);
static BUILD_LOCK: Mutex<()> = Mutex::new(());

fn shared_build_cache_dir() -> PathBuf {
    std::env::var_os("NOCT_BUILD_CACHE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("noctivue-target-cache"))
}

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
fn llvm_mutable_statics_keep_state_across_calls() {
    let _build_lock = BUILD_LOCK.lock().expect("lock native build fixture");
    if !clang_available() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install Clang to validate LLVM CLI builds"
        );
        eprintln!("skipping LLVM mutable static regression: clang is not installed");
        return;
    }

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "noctivue-llvm-statics-{}-{id}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp directory");
    let source = dir.join("main.nv");
    let executable = dir.join(format!("llvm-statics{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(
        &source,
        "static mut counter: Int = 0\n\nfn increment() -> Int:\n    counter += 1\n    counter\n\nmain():\n    print(\"{increment()}:{increment()}\")\n",
    )
    .expect("write fixture");

    let build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&executable)
        .output()
        .expect("build LLVM static fixture");
    assert!(
        build.status.success(),
        "LLVM mutable static build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let run = Command::new(&executable)
        .output()
        .expect("run LLVM static fixture");
    assert!(
        run.status.success(),
        "LLVM mutable static program failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), "1:2");
    std::fs::remove_dir_all(dir).expect("remove fixture directory");
}

#[test]
fn llvm_c_ffi_strlen_round_trip() {
    let _build_lock = BUILD_LOCK.lock().expect("lock native build fixture");
    if !clang_available() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install Clang to validate LLVM C FFI"
        );
        eprintln!("skipping LLVM C FFI smoke: clang is not installed");
        return;
    }

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("noctivue-llvm-ffi-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp directory");
    let source = dir.join("main.nv");
    let executable = dir.join(format!("llvm-ffi{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(
        &source,
        "extern \"C\" fn noctivue_rt_string_to_cstr(value: String) -> Ptr<Char>\nextern \"C\" fn strlen(value: Ptr<Char>) -> Int\n\nmain():\n    unsafe:\n        let cstr = noctivue_rt_string_to_cstr(\"native ffi\")\n        let length = strlen(cstr)\n        print(\"{length}\")\n",
    )
    .expect("write fixture");

    let build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&executable)
        .output()
        .expect("build LLVM C FFI fixture");
    assert!(
        build.status.success(),
        "LLVM C FFI build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let run = Command::new(&executable)
        .output()
        .expect("run LLVM C FFI fixture");
    assert!(
        run.status.success(),
        "LLVM C FFI executable failed: {:?}; stderr: {}",
        run.status.code(),
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), "10");
    std::fs::remove_dir_all(dir).expect("remove fixture directory");
}

#[test]
fn native_backends_round_trip_scalar_c_abi_in_both_directions() {
    let _build_lock = BUILD_LOCK.lock().expect("lock native build fixture");
    if !clang_available() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install Clang to validate native C ABI round-trips"
        );
        eprintln!("skipping native C ABI round-trip: clang is not installed");
        return;
    }

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("noctivue-c-abi-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp directory");
    let source = dir.join("main.nv");
    let c_source = dir.join("c_helper.c");
    let c_object = dir.join(format!(
        "c_helper{}",
        if cfg!(windows) { ".obj" } else { ".o" }
    ));
    std::fs::write(
        &source,
        r#"extern "C" fn noctivue_abi_mix(number: Int, fraction: Float, flag: Bool) -> Int
extern "C" fn noctivue_abi_apply(callback: extern "C" fn(Int) -> Int, value: Int) -> Int
extern "C" fn noctivue_abi_check_pair() -> Int
extern "C" fn noctivue_abi_i8(value: Int8) -> Int8
extern "C" fn noctivue_abi_i16(value: Int16) -> Int16
extern "C" fn noctivue_abi_i32(value: Int32) -> Int32
extern "C" fn noctivue_abi_u8(value: UInt8) -> UInt8
extern "C" fn noctivue_abi_u16(value: UInt16) -> UInt16
extern "C" fn noctivue_abi_u32(value: UInt32) -> UInt32
extern "C" fn noctivue_abi_f32(value: Float32) -> Float32

extern "C" export fn noctivue_add(left: Int, right: Int) -> Int:
    left + right
extern "C" export fn noctivue_float(value: Float) -> Float:
    value
extern "C" export fn noctivue_bool(value: Bool) -> Bool:
    value
extern "C" export fn noctivue_char(value: Char) -> Char:
    value
extern "C" export fn noctivue_ptr(value: Ptr<Char>) -> Ptr<Char>:
    value
#[repr(C)]
struct PointerPair:
    tag: Int32
    value: Ptr<Char>
extern "C" export fn noctivue_increment(value: Int) -> Int:
    value + 1
extern "C" export fn noctivue_passthrough_pair(value: Ptr<PointerPair>) -> Ptr<PointerPair>:
    value
extern "C" export fn noctivue_callback_round_trip(value: Int) -> Int:
    unsafe:
        let result = noctivue_abi_apply(noctivue_increment, value)
    result
extern "C" export fn noctivue_call_i8(value: Int8) -> Int8:
    unsafe:
        let result = noctivue_abi_i8(value)
    result
extern "C" export fn noctivue_call_i16(value: Int16) -> Int16:
    unsafe:
        let result = noctivue_abi_i16(value)
    result
extern "C" export fn noctivue_call_i32(value: Int32) -> Int32:
    unsafe:
        let result = noctivue_abi_i32(value)
    result
extern "C" export fn noctivue_call_u8(value: UInt8) -> UInt8:
    unsafe:
        let result = noctivue_abi_u8(value)
    result
extern "C" export fn noctivue_call_u16(value: UInt16) -> UInt16:
    unsafe:
        let result = noctivue_abi_u16(value)
    result
extern "C" export fn noctivue_call_u32(value: UInt32) -> UInt32:
    unsafe:
        let result = noctivue_abi_u32(value)
    result
extern "C" export fn noctivue_call_f32(value: Float32) -> Float32:
    unsafe:
        let result = noctivue_abi_f32(value)
    result
extern "C" export fn noctivue_double_i8(value: Int8) -> Int8:
    value + value
extern "C" export fn noctivue_double_u8(value: UInt8) -> UInt8:
    value + value
extern "C" export fn noctivue_double_f32(value: Float32) -> Float32:
    value + value
extern "C" export fn noctivue_divide_i8_min(value: Int8) -> Int8:
    value / -1
extern "C" export fn noctivue_remainder_u8(value: UInt8) -> UInt8:
    value % 10
extern "C" export fn noctivue_remainder_i8(value: Int8) -> Int8:
    value % 10
extern "C" export fn noctivue_divide_u16(value: UInt16) -> UInt16:
    value / 2
extern "C" export fn noctivue_underflow_u8(value: UInt8) -> UInt8:
    value - 1
extern "C" export fn noctivue_less_i8(left: Int8, right: Int8) -> Bool:
    left < right
extern "C" export fn noctivue_remainder_f32(value: Float32) -> Float32:
    value % 2.0

main():
    unsafe:
        let result = noctivue_abi_mix(40, 1.5, true)
        let callback_result = noctivue_abi_apply(noctivue_increment, 41)
        let pair_result = noctivue_abi_check_pair()
        print("{result}:{callback_result}:{pair_result}")
"#,
    )
    .expect("write Noctivue ABI fixture");
    std::fs::write(
        &c_source,
        r#"#include <stdint.h>
typedef struct { int32_t tag; char *value; } PointerPair;
extern PointerPair *noctivue_passthrough_pair(PointerPair *value);
int64_t noctivue_abi_mix(int64_t number, double fraction, _Bool flag) { return number + (int64_t)fraction + flag; }
int64_t noctivue_abi_apply(int64_t (*callback)(int64_t), int64_t value) { return callback(value); }
int64_t noctivue_abi_check_pair(void) {
    char text[] = "pair";
    PointerPair pair = { 41, text };
    PointerPair *result = noctivue_passthrough_pair(&pair);
    return result == &pair && result->tag == 41 && result->value == text ? 42 : 0;
}
int8_t noctivue_abi_i8(int8_t value) { return value; }
int16_t noctivue_abi_i16(int16_t value) { return value; }
int32_t noctivue_abi_i32(int32_t value) { return value; }
uint8_t noctivue_abi_u8(uint8_t value) { return value; }
uint16_t noctivue_abi_u16(uint16_t value) { return value; }
uint32_t noctivue_abi_u32(uint32_t value) { return value; }
float noctivue_abi_f32(float value) { return value; }
"#,
    )
    .expect("write C ABI fixture");

    let c_build = Command::new("clang")
        .arg("-c")
        .arg(&c_source)
        .arg("-o")
        .arg(&c_object)
        .output()
        .expect("compile C ABI fixture");
    assert!(
        c_build.status.success(),
        "C ABI helper compilation failed:\n{}",
        String::from_utf8_lossy(&c_build.stderr)
    );

    let runtime_native = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("runtime-native")
        .canonicalize()
        .expect("resolve runtime-native path");
    let main_rs = r#"#[used]
static ROOT_RUNTIME: unsafe extern "C" fn(*const u8) = runtime_native::noctivue_rt_print;

extern "C" {
    fn noctivue_main();
    fn noctivue_increment(value: i64) -> i64;
    fn noctivue_callback_round_trip(value: i64) -> i64;
    fn noctivue_passthrough_pair(value: *mut PointerPair) -> *mut PointerPair;
    fn noctivue_add(left: i64, right: i64) -> i64;
    fn noctivue_float(value: f64) -> f64;
    fn noctivue_bool(value: bool) -> bool;
    fn noctivue_char(value: u32) -> u32;
    fn noctivue_ptr(value: *mut u8) -> *mut u8;
    fn noctivue_call_i8(value: i8) -> i8;
    fn noctivue_call_i16(value: i16) -> i16;
    fn noctivue_call_i32(value: i32) -> i32;
    fn noctivue_call_u8(value: u8) -> u8;
    fn noctivue_call_u16(value: u16) -> u16;
    fn noctivue_call_u32(value: u32) -> u32;
    fn noctivue_call_f32(value: f32) -> f32;
    fn noctivue_double_i8(value: i8) -> i8;
    fn noctivue_double_u8(value: u8) -> u8;
    fn noctivue_double_f32(value: f32) -> f32;
    fn noctivue_divide_i8_min(value: i8) -> i8;
    fn noctivue_remainder_u8(value: u8) -> u8;
    fn noctivue_remainder_i8(value: i8) -> i8;
    fn noctivue_divide_u16(value: u16) -> u16;
    fn noctivue_underflow_u8(value: u8) -> u8;
    fn noctivue_less_i8(left: i8, right: i8) -> bool;
    fn noctivue_remainder_f32(value: f32) -> f32;
}

#[repr(C)]
struct PointerPair {
    tag: i32,
    value: *mut u8,
}

fn main() {
    unsafe {
        noctivue_main();
        assert_eq!(noctivue_increment(41), 42);
        assert_eq!(noctivue_callback_round_trip(41), 42);
        let mut pair = PointerPair { tag: 41, value: 1usize as *mut u8 };
        let pair_pointer = &mut pair as *mut PointerPair;
        assert_eq!(noctivue_passthrough_pair(pair_pointer), pair_pointer);
        assert_eq!(noctivue_add(40, 2), 42);
        assert_eq!(noctivue_float(1.25), 1.25);
        assert!(noctivue_bool(true));
        assert_eq!(noctivue_char(65), 65);
        let pointer = 1usize as *mut u8;
        assert_eq!(noctivue_ptr(pointer), pointer);
        assert_eq!(noctivue_call_i8(i8::MIN), i8::MIN);
        assert_eq!(noctivue_call_i16(i16::MIN), i16::MIN);
        assert_eq!(noctivue_call_i32(i32::MIN), i32::MIN);
        assert_eq!(noctivue_call_u8(u8::MAX), u8::MAX);
        assert_eq!(noctivue_call_u16(u16::MAX), u16::MAX);
        assert_eq!(noctivue_call_u32(u32::MAX), u32::MAX);
        assert_eq!(noctivue_call_f32(3.125), 3.125);
        assert_eq!(noctivue_double_i8(100), -56);
        assert_eq!(noctivue_double_u8(200), 144);
        assert_eq!(noctivue_double_f32(1.25), 2.5);
        assert_eq!(noctivue_divide_i8_min(i8::MIN), i8::MIN);
        assert_eq!(noctivue_remainder_u8(u8::MAX), 5);
        assert_eq!(noctivue_remainder_i8(-27), -7);
        assert_eq!(noctivue_divide_u16(u16::MAX), 32767);
        assert_eq!(noctivue_underflow_u8(0), u8::MAX);
        assert!(noctivue_less_i8(-1, 1));
        assert!(!noctivue_less_i8(1, -1));
        assert_eq!(noctivue_remainder_f32(5.75), 1.75);
    }
}
"#;

    for backend in ["cranelift", "llvm"] {
        let crate_dir = dir.join(backend);
        std::fs::create_dir_all(crate_dir.join("src")).expect("create ABI caller crate");
        let noct_object = crate_dir.join(if cfg!(windows) {
            "noctivue.obj"
        } else {
            "noctivue.o"
        });
        std::fs::copy(&c_object, crate_dir.join(&c_object.file_name().unwrap()))
            .expect("copy C helper object");
        let output = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
            .arg("build")
            .arg(&source)
            .arg("--backend")
            .arg(backend)
            .arg(format!("--emit-object={}", noct_object.display()))
            .output()
            .expect("emit Noctivue ABI object");
        assert!(
            output.status.success(),
            "{backend} ABI object emission failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        std::fs::write(
            crate_dir.join("Cargo.toml"),
            format!(
                "[package]\nname = \"abi_client_{backend}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nruntime-native = {{ path = {:?} }}\n",
                runtime_native.to_string_lossy()
            ),
        )
        .expect("write ABI caller manifest");
        std::fs::write(crate_dir.join("build.rs"), r#"fn main() {
    let root = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg={}", std::path::Path::new(&root).join(if cfg!(windows) { "noctivue.obj" } else { "noctivue.o" }).display());
    println!("cargo:rustc-link-arg={}", std::path::Path::new(&root).join(if cfg!(windows) { "c_helper.obj" } else { "c_helper.o" }).display());
}
"#).expect("write ABI caller build script");
        std::fs::write(crate_dir.join("src").join("main.rs"), main_rs).expect("write ABI caller");

        let caller = Command::new("cargo")
            .arg("run")
            .arg("--quiet")
            .arg("--manifest-path")
            .arg(crate_dir.join("Cargo.toml"))
            .current_dir(&crate_dir)
            .env("CARGO_TARGET_DIR", shared_build_cache_dir())
            .output()
            .expect("build and run external ABI caller");
        assert!(
            caller.status.success(),
            "{backend} external ABI caller failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&caller.stdout),
            String::from_utf8_lossy(&caller.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&caller.stdout), "42:42:42");
    }

    std::fs::remove_dir_all(dir).expect("remove fixture directory");
}

#[test]
fn cli_emits_explicit_cross_target_objects() {
    let _build_lock = BUILD_LOCK.lock().expect("lock native build fixture");
    if !clang_available() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install Clang to validate cross-target object emission"
        );
        eprintln!("skipping CLI cross-target smoke: clang is not installed");
        return;
    }

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "noctivue-target-objects-{}-{id}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp directory");
    let source = dir.join("main.nv");
    std::fs::write(
        &source,
        "extern \"C\" export fn noctivue_add(left: Int, right: Int) -> Int:\n    left + right\nmain():\n    let answer = noctivue_add(40, 2)\n",
    )
    .expect("write fixture");

    for (backend, triple, extension) in [
        ("cranelift", "x86_64-pc-windows-msvc", "obj"),
        ("llvm", "aarch64-unknown-linux-gnu", "o"),
    ] {
        let object = dir.join(format!("{backend}.{extension}"));
        let build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
            .arg("build")
            .arg(&source)
            .arg("--backend")
            .arg(backend)
            .arg("--target")
            .arg(triple)
            .arg(format!("--emit-object={}", object.display()))
            .output()
            .expect("emit target object");
        assert!(
            build.status.success(),
            "{backend} failed to emit {triple} object:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        assert!(
            std::fs::metadata(&object)
                .expect("stat target object")
                .len()
                > 0,
            "{backend} emitted an empty object for {triple}"
        );
    }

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
fn compares_fixed_width_aggregate_semantics_across_backends() {
    let _build_lock = BUILD_LOCK.lock().expect("lock native build fixture");
    let has_clang = clang_available();
    assert!(
        has_clang || std::env::var_os("CI").is_none(),
        "CI must install Clang to validate LLVM fixed-width aggregate lowering"
    );

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "noctivue-fixed-width-aggregate-{}-{id}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp directory");
    let source = dir.join("main.nv");
    let llvm_executable = dir.join(format!("llvm-widths{}", std::env::consts::EXE_SUFFIX));
    let cranelift_executable =
        dir.join(format!("cranelift-widths{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(
        &source,
        r#"struct Widths:
    signed: Int8
    unsigned: UInt16
    fraction: Float32

fn identity(value: Widths) -> Widths:
    value

main():
    var values = identity(Widths { signed: 120, unsigned: 65000, fraction: 1.25 })
    values.signed = values.signed + 20
    values.unsigned = values.unsigned + 1000
    values.fraction = values.fraction + 0.5
    print("{values.signed}|{values.unsigned}|{values.fraction}")
"#,
    )
    .expect("write fixed-width aggregate fixture");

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
    assert!(
        interpreted.status.success(),
        "interpreter failed:\n{}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert_eq!(interpreted.stdout, b"-116|464|1.75");
    assert_eq!(vm.status.code(), interpreted.status.code());
    assert_eq!(vm.stdout, interpreted.stdout);

    let cranelift_build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg("--backend")
        .arg("cranelift")
        .arg("-o")
        .arg(&cranelift_executable)
        .output()
        .expect("build Cranelift fixed-width fixture");
    assert!(
        cranelift_build.status.success(),
        "Cranelift build failed:\n{}",
        String::from_utf8_lossy(&cranelift_build.stderr)
    );
    let cranelift_run = Command::new(&cranelift_executable)
        .output()
        .expect("run Cranelift fixed-width fixture");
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
            .expect("build LLVM fixed-width fixture");
        assert!(
            llvm_build.status.success(),
            "LLVM build failed:\n{}",
            String::from_utf8_lossy(&llvm_build.stderr)
        );
        let llvm_run = Command::new(&llvm_executable)
            .output()
            .expect("run LLVM fixed-width fixture");
        assert_eq!(llvm_run.status.code(), interpreted.status.code());
        assert_eq!(llvm_run.stdout, interpreted.stdout);
    }

    std::fs::remove_dir_all(dir).expect("remove fixture directory");
}

#[test]
fn lowers_bitwise_and_pointer_integer_casts_on_native_backends() {
    let _build_lock = BUILD_LOCK.lock().expect("lock native build fixture");
    let has_clang = clang_available();
    assert!(
        has_clang || std::env::var_os("CI").is_none(),
        "CI must install Clang to validate LLVM bitwise and cast lowering"
    );

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "noctivue-bitwise-casts-{}-{id}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp directory");
    let source = dir.join("main.nv");
    std::fs::write(
        &source,
        r#"extern "C" export fn cast_address(pointer: *const Int) -> *const Int:
    unsafe:
        let address = pointer as Int
        let restored = address as *const Int
    restored

fn inverted(value: Int8) -> Int8:
    ~value

fn char_at(value: String, index: Int) -> Char:
    value[index]

main():
    let bits = ((13 & 7) | (8 ^ 3)) + ((1 << 3) + ((-16) >> 2)) + (~0)
    let selected = char_at("Aé🙂", 2)
    print("{bits}|{inverted(0)}|{selected}")
"#,
    )
    .expect("write bitwise and cast fixture");
    let source_path = source.to_string_lossy();
    let interpreted = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("run")
        .arg(source_path.as_ref())
        .output()
        .expect("run bitwise and cast fixture");
    let vm = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("run-vm")
        .arg(source_path.as_ref())
        .output()
        .expect("run bitwise and cast fixture in NIR VM");
    assert!(
        interpreted.status.success(),
        "interpreter failed:\n{}",
        String::from_utf8_lossy(&interpreted.stderr)
    );
    assert_eq!(interpreted.stdout, "18|-1|🙂".as_bytes());
    assert_eq!(vm.status.code(), interpreted.status.code());
    assert_eq!(vm.stdout, interpreted.stdout);

    for backend in ["cranelift", "llvm"] {
        if backend == "llvm" && !has_clang {
            continue;
        }
        let executable = dir.join(format!("{backend}{}", std::env::consts::EXE_SUFFIX));
        let build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
            .arg("build")
            .arg(&source)
            .arg("--backend")
            .arg(backend)
            .arg("-o")
            .arg(&executable)
            .output()
            .expect("build native bitwise and cast fixture");
        assert!(
            build.status.success(),
            "{backend} build failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&executable)
            .output()
            .expect("run native bitwise and cast fixture");
        assert_eq!(run.status.code(), interpreted.status.code(), "{backend}");
        assert_eq!(run.stdout, interpreted.stdout, "{backend}");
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
