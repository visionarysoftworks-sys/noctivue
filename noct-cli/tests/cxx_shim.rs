use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

fn shared_build_cache_dir() -> PathBuf {
    std::env::var_os("NOCT_BUILD_CACHE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("noctivue-target-cache"))
}

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("noctivue-cxx-shim-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&path).expect("create C++ shim test directory");
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(command: &mut Command, description: &str) -> Output {
    command.output().unwrap_or_else(|error| {
        panic!("could not {description}: {error}");
    })
}

fn cxx_compiler() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("CXX") {
        let path = PathBuf::from(path);
        return (path.is_file()
            || Command::new(&path)
                .arg("--version")
                .output()
                .map(|output| output.status.success())
                .unwrap_or(false))
        .then_some(path);
    }
    if cfg!(windows) {
        let candidates = [
            PathBuf::from(r"C:\Program Files\LLVM\bin\clang++.exe"),
            PathBuf::from("clang++.exe"),
        ];
        return candidates.into_iter().find(|path| {
            path.is_file()
                || Command::new(path)
                    .arg("--version")
                    .output()
                    .map(|output| output.status.success())
                    .unwrap_or(false)
        });
    }
    ["clang++", "g++"]
        .into_iter()
        .find(|name| {
            Command::new(name)
                .arg("--version")
                .output()
                .map(|output| output.status.success())
                .unwrap_or(false)
        })
        .map(PathBuf::from)
}

fn toolchain_failure(output: &Output) -> String {
    format!(
        "status: {:?}\nstdout:\n{}\nstderr:\n{}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn append_search_path(command: &mut Command, name: &str, path: &PathBuf) {
    let mut paths = std::env::var_os(name)
        .map(|value| std::env::split_paths(&value).collect::<Vec<_>>())
        .unwrap_or_default();
    paths.push(path.clone());
    command.env(
        name,
        std::env::join_paths(paths).expect("join toolchain search paths"),
    );
}

#[test]
fn cxx_shim_generates_bindings_and_round_trips_under_asan() {
    let temp = TempDir::new();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("cxx_shim");
    let generated_dir = temp.0.join("generated");
    let generated = run(
        Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
            .arg("cxx-shim")
            .arg(fixture.join("bindings.json"))
            .arg("--out-dir")
            .arg(&generated_dir),
        "generate C++ shim",
    );
    assert!(
        generated.status.success(),
        "C++ shim generation failed:\n{}",
        toolchain_failure(&generated)
    );

    let bindings = std::fs::read_to_string(generated_dir.join("sample_cxx_bindings.nv"))
        .expect("read generated Noctivue bindings");
    let source =
        std::fs::read_to_string(fixture.join("round_trip.nv")).expect("read C++ round-trip source");
    let combined_source = temp.0.join("round_trip.nv");
    std::fs::write(&combined_source, format!("{bindings}\n{source}"))
        .expect("write combined Noctivue source");

    let object_ext = if cfg!(windows) { "obj" } else { "o" };
    let noct_object = temp.0.join(format!("noctivue.{object_ext}"));
    let build = run(
        Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
            .arg("build")
            .arg(&combined_source)
            .arg("--backend")
            .arg("cranelift")
            .arg(format!("--emit-object={}", noct_object.display())),
        "emit Noctivue object",
    );
    assert!(
        build.status.success(),
        "Noctivue object emission failed:\n{}",
        toolchain_failure(&build)
    );

    let windows_asan = cfg!(windows)
        && std::env::var("NOCT_CXX_SHIM_ASAN")
            .map(|value| value == "1")
            .unwrap_or(false);
    let use_asan = cfg!(target_os = "linux") || windows_asan;
    if !use_asan && !cfg!(windows) {
        assert!(
            std::env::var_os("CI").is_none(),
            "the C++ shim integration currently supports Linux and Windows"
        );
        eprintln!("skipping C++ shim integration on this target");
        return;
    }

    let Some(cxx) = cxx_compiler() else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install clang++ for the C++ shim ASan gate"
        );
        eprintln!("skipping C++ ASan execution: clang++/g++ is not installed");
        return;
    };

    let shim_source = generated_dir.join("sample_cxx_shim.cpp");
    let shim_object = temp.0.join(format!("shim.{object_ext}"));
    let library_object = temp.0.join(format!("record.{object_ext}"));
    for (source, object) in [
        (&shim_source, &shim_object),
        (&fixture.join("record.cpp"), &library_object),
    ] {
        let mut command = Command::new(&cxx);
        command
            .arg("-std=c++17")
            .arg("-I")
            .arg(&fixture)
            .arg("-c")
            .arg(source)
            .arg("-o")
            .arg(object)
            .current_dir(&fixture);
        if use_asan {
            command
                .arg("-g")
                .arg("-O1")
                .arg("-fsanitize=address")
                .arg("-fno-omit-frame-pointer");
        }
        let compile = run(&mut command, "compile C++ shim");
        assert!(
            compile.status.success(),
            "AddressSanitizer C++ compilation failed:\n{}",
            toolchain_failure(&compile)
        );
    }

    let runtime_native = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("runtime-native")
        .canonicalize()
        .expect("resolve runtime-native path");
    let client = temp.0.join("client");
    std::fs::create_dir_all(client.join("src")).expect("create C++ shim caller");
    let manifest_path = runtime_native.to_string_lossy().replace('\\', "\\\\");
    std::fs::write(
        client.join("Cargo.toml"),
        format!(
            "[package]\nname = \"cxx_shim_asan_client\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\nruntime-native = {{ path = \"{manifest_path}\" }}\n"
        ),
    )
    .expect("write C++ shim caller manifest");
    std::fs::write(
        client.join("build.rs"),
        r#"fn main() {
    let root = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let ext = if cfg!(windows) { "obj" } else { "o" };
    for stem in ["noctivue", "shim", "record"] {
        let object = format!("{stem}.{ext}");
        println!("cargo:rustc-link-arg={}", std::path::Path::new(&root).join(object).display());
    }
    if cfg!(target_os = "linux") {
        println!("cargo:rustc-link-arg=-fsanitize=address");
        println!("cargo:rustc-link-arg=-lstdc++");
    }
}
"#,
    )
    .expect("write C++ shim caller build script");
    std::fs::copy(&noct_object, client.join(format!("noctivue.{object_ext}")))
        .expect("copy Noctivue object");
    std::fs::copy(&shim_object, client.join(format!("shim.{object_ext}")))
        .expect("copy generated shim object");
    std::fs::copy(&library_object, client.join(format!("record.{object_ext}")))
        .expect("copy C++ library object");
    std::fs::write(
        client.join("src").join("main.rs"),
        r#"#[used]
static ROOT_RUNTIME: unsafe extern "C" fn(*const u8) = runtime_native::noctivue_rt_print;

extern "C" {
    fn noctivue_main();
    fn noctivue_cxx_round_trip() -> i64;
}

fn main() {
    unsafe {
        noctivue_main();
        assert_eq!(noctivue_cxx_round_trip(), 42);
    }
}
"#,
    )
    .expect("write C++ shim caller");

    let mut cargo = Command::new("cargo");
    cargo
        .arg("run")
        .arg("--quiet")
        .arg("--manifest-path")
        .arg(client.join("Cargo.toml"))
        .current_dir(&client)
        .env("CARGO_TARGET_DIR", shared_build_cache_dir());
    if cfg!(target_os = "linux") {
        cargo.env("CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER", &cxx);
    }
    if windows_asan {
        let resource = run(
            Command::new(&cxx).arg("-print-resource-dir"),
            "locate Clang runtime libraries",
        );
        assert!(
            resource.status.success(),
            "could not locate Clang runtime libraries:\n{}",
            toolchain_failure(&resource)
        );
        let resource = PathBuf::from(String::from_utf8_lossy(&resource.stdout).trim())
            .join("lib")
            .join("windows");
        append_search_path(&mut cargo, "LIB", &resource);
        append_search_path(&mut cargo, "PATH", &resource);
    }
    let caller = run(&mut cargo, "build and run C++ shim caller");
    assert!(
        caller.status.success(),
        "C++ shim round-trip failed:\n{}",
        toolchain_failure(&caller)
    );
}
