use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

fn compiler_path_with_toolchain_first(compiler: &std::ffi::OsStr) -> Option<std::ffi::OsString> {
    if !cfg!(all(windows, target_env = "gnu")) {
        return None;
    }
    let compiler_dir = Path::new(compiler)
        .parent()
        .filter(|path| !path.as_os_str().is_empty())?;
    let current_path = std::env::var_os("PATH")?;
    let paths =
        std::iter::once(compiler_dir.to_path_buf()).chain(std::env::split_paths(&current_path));
    Some(std::env::join_paths(paths).expect("join MinGW runtime search path"))
}

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "noctivue-package-build-{}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(&path).expect("create package build fixture");
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(command: &mut Command, description: &str) -> Output {
    command.output().unwrap_or_else(|error| {
        panic!("could not {description}: {error}");
    })
}

fn rustc() -> std::ffi::OsString {
    std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into())
}

fn npm() -> Command {
    #[cfg(windows)]
    {
        let mut command = Command::new("cmd.exe");
        command.args(["/C", "npm.cmd"]);
        command
    }
    #[cfg(not(windows))]
    {
        Command::new("npm")
    }
}

fn tree_size(root: &Path) -> u64 {
    std::fs::read_dir(root)
        .expect("read packaged runtime tree")
        .map(|entry| {
            let entry = entry.expect("read packaged runtime entry");
            let file_type = entry.file_type().expect("read packaged runtime file type");
            if file_type.is_dir() {
                tree_size(&entry.path())
            } else {
                assert!(file_type.is_file(), "unexpected packaged runtime entry");
                entry
                    .metadata()
                    .expect("read packaged runtime metadata")
                    .len()
            }
        })
        .sum()
}

fn assemble_component(
    wasm_tools: &std::ffi::OsStr,
    wat_path: &std::path::Path,
    component_path: &std::path::Path,
    wat_source: &str,
    description: &str,
) {
    std::fs::write(wat_path, wat_source).expect("write component WAT fixture");
    let assemble = run(
        Command::new(wasm_tools)
            .arg("parse")
            .arg(wat_path)
            .arg("-o")
            .arg(component_path),
        &format!("assemble {description}"),
    );
    assert!(
        assemble.status.success(),
        "wasm-tools could not assemble {description}:\n{}",
        String::from_utf8_lossy(&assemble.stderr)
    );
    let validation = run(
        Command::new(wasm_tools).arg("validate").arg(component_path),
        &format!("validate {description}"),
    );
    assert!(
        validation.status.success(),
        "wasm-tools rejected {description}:\n{}",
        String::from_utf8_lossy(&validation.stderr)
    );
}

#[test]
fn native_build_links_a_packaged_c_shim_and_copies_runtime_sidecars() {
    let scratch = Scratch::new();
    let project = &scratch.0;
    let dependency = project.join("deps").join("verify");
    std::fs::create_dir_all(dependency.join("lib")).unwrap();
    std::fs::create_dir_all(dependency.join("runtime")).unwrap();
    std::fs::write(
        dependency.join("verify.rs"),
        "#[no_mangle]\npub extern \"C\" fn verify_value(value: i32) {\n    if value != 42 { std::process::abort(); }\n}\n",
    )
    .unwrap();
    let target_output = run(&mut Command::new(rustc()).arg("-vV"), "query rustc target");
    assert!(
        target_output.status.success(),
        "rustc target query failed:\n{}",
        String::from_utf8_lossy(&target_output.stderr)
    );
    let target_info = String::from_utf8_lossy(&target_output.stdout);
    let host = target_info
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .expect("rustc host target");
    let object_extension = if host.contains("windows") { "obj" } else { "o" };
    let object_path = dependency
        .join("lib")
        .join(format!("verify.{object_extension}"));
    let compile = run(
        Command::new(rustc())
            .arg("--crate-type=lib")
            .arg("--emit=obj")
            .arg("--target")
            .arg(host)
            .arg(dependency.join("verify.rs"))
            .arg("-o")
            .arg(&object_path),
        "compile the C ABI fixture",
    );
    assert!(
        compile.status.success(),
        "C ABI fixture compilation failed:\n{}",
        String::from_utf8_lossy(&compile.stderr)
    );

    std::fs::write(
        dependency.join("runtime").join("support.dat"),
        b"runtime sidecar",
    )
    .unwrap();
    std::fs::write(
        project.join("nestpkg.nvpm"),
        "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    verify:\n        version: =1.0.0\n        tier: c-shim\n        path: deps/verify\n",
    )
    .unwrap();
    std::fs::write(
        dependency.join("nestpkg.nvpm"),
        format!(
            "package:\n    name: verify\n    version: 1.0.0\n    integration:\n        artifacts:\n            any:\n                path: lib/verify.{object_extension}\n                runtime:\n                    support.dat: runtime/support.dat\n"
        ),
    )
    .unwrap();
    std::fs::write(
        project.join("main.nv"),
        "extern \"C\" fn verify_value(value: Int32) -> Unit\n\nfn main():\n    unsafe:\n        verify_value(42)\n",
    )
    .unwrap();

    let executable = project.join(if cfg!(windows) { "app.exe" } else { "app" });
    let build = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .arg("build")
            .arg("main.nv")
            .arg("--backend")
            .arg("cranelift")
            .arg("-o")
            .arg(&executable)
            .current_dir(project),
        "build the packaged C shim",
    );
    assert!(
        build.status.success(),
        "package build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );

    let execution = run(&mut Command::new(&executable), "run the packaged C shim");
    assert!(
        execution.status.success(),
        "C shim executable failed: {:?}",
        execution.status
    );
    assert_eq!(
        std::fs::read(project.join("support.dat")).unwrap(),
        b"runtime sidecar"
    );
}

#[test]
fn native_build_generates_and_runs_foreign_runtime_bindings() {
    let scratch = Scratch::new();
    let project = &scratch.0;
    let provider = project.join("deps").join("semver_js");
    std::fs::create_dir_all(provider.join("lib")).unwrap();
    std::fs::write(
        project.join("nestpkg.nvpm"),
        "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    semver_js:\n        version: =7.7.2\n        tier: foreign-runtime\n        opt_in: true\n        path: deps/semver_js\n",
    )
    .unwrap();
    std::fs::write(
        provider.join("nestpkg.nvpm"),
        "package:\n    name: semver_js\n    version: 7.7.2\n    integration:\n        descriptor:\n            kind: foreign-runtime\n            runtime: node\n            version: 24.23.0\n            entrypoint: index.js\n            bindings: bindings.json\n",
    )
    .unwrap();
    std::fs::write(
        provider.join("index.js"),
        "module.exports = {\n\
             valid: (s) => /^\\d+\\.\\d+\\.\\d+$/.test(s),\n\
             lookup: (s) => s === \"missing\" ? null : `found:${s}`\n\
         };\n",
    )
    .unwrap();
    std::fs::write(
        provider.join("bindings.json"),
        r#"{"version":1,"functions":[{"name":"valid","export":"valid","parameters":[{"name":"version","ty":"string"}],"returns":"bool"},{"name":"lookup","export":"lookup","parameters":[{"name":"key","ty":"string"}],"returns":"string","nullable":true}]}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("main.nv"),
        "fn main():\n    let result = noct_foreign_semver_5fjs_valid(\"1.2.3\")\n    let maybe = noct_foreign_semver_5fjs_lookup(\"missing\")\n",
    )
    .unwrap();

    let executable = project.join(if cfg!(windows) { "app.exe" } else { "app" });
    let build = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .arg("build")
            .arg("main.nv")
            .arg("--backend")
            .arg("cranelift")
            .arg("-o")
            .arg(&executable)
            .current_dir(project),
        "build the foreign-runtime binding fixture",
    );
    assert!(
        build.status.success(),
        "foreign-runtime build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(
        project
            .join("noct_modules")
            .join("semver_5fjs")
            .join("index.js")
            .is_file(),
        "foreign-runtime module tree was not packaged beside the executable"
    );

    if std::env::var("NOCT_REQUIRE_NODE_WORKER").as_deref() != Ok("1") {
        return;
    }
    let execution = run(
        &mut Command::new(&executable),
        "run the packaged foreign-runtime binding fixture",
    );
    assert!(
        execution.status.success(),
        "foreign-runtime executable failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&execution.stdout),
        String::from_utf8_lossy(&execution.stderr)
    );
    assert!(execution.stdout.is_empty());
}

#[test]
fn native_build_runs_pinned_upstream_semver_package_when_required() {
    if std::env::var("NOCT_REQUIRE_UPSTREAM_SEMVER").as_deref() != Ok("1") {
        return;
    }

    const SEMVER_INTEGRITY: &str =
        "sha512-RF0Fw+rO5AMf9MAyaRXI4AV0Ulj5lMHqVxxdSgiVbixSCXoEmmX/jk0CuJw4+3SqroYO9VoUh+HcuJivvtJemA==";
    let scratch = Scratch::new();
    let project = &scratch.0;
    let provider = project.join("deps").join("semver_js");
    let downloads = project.join("downloads");
    std::fs::create_dir_all(&provider).unwrap();
    std::fs::create_dir_all(&downloads).unwrap();

    let metadata = run(
        npm().args(["view", "semver@7.7.2", "dist.integrity", "--json"]),
        "read the pinned semver registry integrity",
    );
    assert!(
        metadata.status.success(),
        "npm could not read semver@7.7.2 metadata:\n{}",
        String::from_utf8_lossy(&metadata.stderr)
    );
    let registry_integrity: String =
        serde_json::from_slice(&metadata.stdout).expect("npm integrity JSON");
    assert_eq!(
        registry_integrity, SEMVER_INTEGRITY,
        "npm registry metadata changed for semver@7.7.2"
    );

    let packed = run(
        npm()
            .arg("pack")
            .arg("semver@7.7.2")
            .arg("--json")
            .arg("--pack-destination")
            .arg(&downloads),
        "download the pinned semver package",
    );
    assert!(
        packed.status.success(),
        "npm could not pack semver@7.7.2:\n{}",
        String::from_utf8_lossy(&packed.stderr)
    );
    let packed: serde_json::Value =
        serde_json::from_slice(&packed.stdout).expect("npm pack JSON output");
    let package = packed
        .as_array()
        .and_then(|packages| packages.first())
        .expect("npm pack returned one package");
    assert_eq!(
        package.get("integrity").and_then(serde_json::Value::as_str),
        Some(SEMVER_INTEGRITY),
        "downloaded semver tarball integrity did not match the registry pin"
    );
    let tarball_name = package
        .get("filename")
        .and_then(serde_json::Value::as_str)
        .expect("npm pack filename");
    let tarball = downloads.join(tarball_name);

    let installed = run(
        npm()
            .arg("install")
            .arg("--prefix")
            .arg(&provider)
            .args(["--ignore-scripts", "--no-audit", "--no-fund"])
            .arg(&tarball),
        "install the verified semver tarball into the provider fixture",
    );
    assert!(
        installed.status.success(),
        "npm could not install verified semver tarball:\n{}",
        String::from_utf8_lossy(&installed.stderr)
    );
    let installed_manifest =
        std::fs::read_to_string(provider.join("node_modules/semver/package.json"))
            .expect("read installed upstream package manifest");
    let installed_manifest: serde_json::Value =
        serde_json::from_str(&installed_manifest).expect("parse upstream package manifest");
    assert_eq!(
        installed_manifest
            .get("version")
            .and_then(serde_json::Value::as_str),
        Some("7.7.2")
    );

    std::fs::write(
        project.join("nestpkg.nvpm"),
        "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    semver_js:\n        version: =7.7.2\n        tier: foreign-runtime\n        opt_in: true\n        path: deps/semver_js\n",
    )
    .unwrap();
    std::fs::write(
        provider.join("nestpkg.nvpm"),
        "package:\n    name: semver_js\n    version: 7.7.2\n    integration:\n        descriptor:\n            kind: foreign-runtime\n            runtime: node\n            version: 24.23.0\n            entrypoint: node_modules/semver/index.js\n            bindings: bindings.json\n",
    )
    .unwrap();
    std::fs::write(
        provider.join("bindings.json"),
        r#"{"version":1,"functions":[{"name":"compare","export":"compare","parameters":[{"name":"left","ty":"string"},{"name":"right","ty":"string"}],"returns":"i32"},{"name":"valid","export":"valid","parameters":[{"name":"version","ty":"string"}],"returns":"string","nullable":true}]}"#,
    )
    .unwrap();
    std::fs::write(
        project.join("main.nv"),
        concat!(
            "fn main():\n",
            "    let valid = noct_foreign_semver_5fjs_valid(\"1.2.3\")\n",
            "    let invalid = noct_foreign_semver_5fjs_valid(\"not-a-version\")\n",
            "    let comparison = noct_foreign_semver_5fjs_compare(\"1.2.3\", \"1.2.4\")\n",
        ),
    )
    .unwrap();

    let executable = project.join(if cfg!(windows) { "app.exe" } else { "app" });
    let build = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .arg("build")
            .arg("main.nv")
            .arg("--backend")
            .arg("cranelift")
            .arg("-o")
            .arg(&executable)
            .current_dir(project),
        "build against the pinned upstream semver package",
    );
    assert!(
        build.status.success(),
        "upstream semver build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(
        project
            .join("noct_modules")
            .join("semver_5fjs")
            .join("node_modules/semver/package.json")
            .is_file(),
        "upstream semver package was not bundled beside the executable"
    );
    let runtime_bytes = tree_size(&project.join("noct_modules/semver_5fjs"));
    let executable_bytes = std::fs::metadata(&executable)
        .expect("read upstream semver executable size")
        .len();
    let started = Instant::now();
    let execution = run(
        &mut Command::new(&executable),
        "run the packaged upstream semver binding",
    );
    let cold_start = started.elapsed();
    assert!(
        execution.status.success(),
        "upstream semver executable failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&execution.stdout),
        String::from_utf8_lossy(&execution.stderr)
    );
    eprintln!(
        "upstream semver evidence: cold_run_ms={} executable_bytes={} foreign_runtime_bytes={runtime_bytes}",
        cold_start.as_millis(),
        executable_bytes
    );
}

#[test]
fn native_build_mixes_all_integration_tiers_frozen_and_offline_when_required() {
    if std::env::var("NOCT_REQUIRE_MIXED_TIER").as_deref() != Ok("1") {
        return;
    }

    let wasm_tools = std::env::var_os("WASM_TOOLS").unwrap_or_else(|| "wasm-tools".into());
    let version = run(
        Command::new(&wasm_tools).arg("--version"),
        "check wasm-tools for mixed-tier acceptance",
    );
    let version_text = format!(
        "{}{}",
        String::from_utf8_lossy(&version.stdout),
        String::from_utf8_lossy(&version.stderr)
    );
    assert!(
        version.status.success() && version_text.contains("1.264.0"),
        "mixed-tier acceptance requires wasm-tools 1.264.0:\n{version_text}"
    );

    let rustc = rustc();
    let target_output = run(&mut Command::new(&rustc).arg("-vV"), "query rustc target");
    assert!(target_output.status.success());
    let target_info = String::from_utf8_lossy(&target_output.stdout);
    let host = target_info
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .expect("rustc host target");
    let object_extension = if host.contains("windows") { "obj" } else { "o" };
    let cxx = std::env::var_os("CXX").unwrap_or_else(|| "c++".into());
    let cxx_path = compiler_path_with_toolchain_first(&cxx);
    let cxx_check = run(
        &mut Command::new(&cxx).arg("--version"),
        "check C++17 compiler",
    );
    assert!(
        cxx_check.status.success(),
        "mixed-tier acceptance requires its configured C++ compiler:\n{}",
        String::from_utf8_lossy(&cxx_check.stderr)
    );

    let scratch = Scratch::new();
    let project = &scratch.0;
    let store = project.join("isolated-store");
    let base = project.join("deps/base");
    let c_shim = project.join("deps/cverify");
    let cxx_shim = project.join("deps/cppcheck");
    let component_package = project.join("deps/math");
    let foreign = project.join("deps/jscheck");
    for path in [
        base.join("lib"),
        c_shim.join("lib"),
        cxx_shim.join("include"),
        cxx_shim.join("src"),
        component_package.join("wit"),
        foreign.clone(),
    ] {
        std::fs::create_dir_all(path).unwrap();
    }
    std::fs::create_dir_all(&store).unwrap();

    std::fs::write(
        base.join("nestpkg.nvpm"),
        "package:\n    name: base\n    version: 1.0.0\n",
    )
    .unwrap();
    std::fs::write(
        base.join("lib/main.nv"),
        "export fn answer() -> Int32:\n    42\n",
    )
    .unwrap();

    let c_object = c_shim
        .join("lib")
        .join(format!("verify.{object_extension}"));
    std::fs::write(
        c_shim.join("verify.rs"),
        "#[no_mangle]\npub extern \"C\" fn verify(value: i32) { if value != 42 { std::process::abort(); } }\n",
    )
    .unwrap();
    let compile_c = run(
        Command::new(&rustc)
            .arg("--crate-type=lib")
            .arg("--emit=obj")
            .arg("--target")
            .arg(host)
            .arg(c_shim.join("verify.rs"))
            .arg("-o")
            .arg(&c_object),
        "compile the mixed-tier C ABI fixture",
    );
    assert!(
        compile_c.status.success(),
        "C ABI fixture compilation failed:\n{}",
        String::from_utf8_lossy(&compile_c.stderr)
    );
    std::fs::write(
        c_shim.join("nestpkg.nvpm"),
        format!(
            "package:\n    name: cverify\n    version: 1.0.0\n    integration:\n        artifacts:\n            any:\n                path: lib/verify.{object_extension}\n"
        ),
    )
    .unwrap();

    std::fs::write(
        cxx_shim.join("nestpkg.nvpm"),
        "package:\n    name: cppcheck\n    version: 1.0.0\n    integration:\n        descriptor:\n            kind: c-headers\n            headers:\n                - include/check.hpp\n            bindings: bindings.json\n        build:\n            kind: cxx-shim\n            inputs:\n                - src/check.cpp\n",
    )
    .unwrap();
    std::fs::write(
        cxx_shim.join("bindings.json"),
        r#"{"version":1,"library":"cppcheck","headers":["include/check.hpp"],"functions":[{"name":"check","cpp_name":"check::value","parameters":[{"name":"value","ty":"i32"}],"returns":"i32"}]}"#,
    )
    .unwrap();
    std::fs::write(
        cxx_shim.join("include/check.hpp"),
        "#pragma once\nnamespace check { int value(int input); }\n",
    )
    .unwrap();
    std::fs::write(
        cxx_shim.join("src/check.cpp"),
        "#include <cstdlib>\n#include \"include/check.hpp\"\nnamespace check { int value(int input) { if (input != 42) std::abort(); return input; } }\n",
    )
    .unwrap();

    std::fs::write(
        component_package.join("wit/world.wit"),
        "package test:math@1.0.0;\nworld math {\n    export add: func(left: u32, right: u32) -> u32;\n}\n",
    )
    .unwrap();
    let wat = component_package.join("component.wat");
    let component = component_package.join("component.wasm");
    assemble_component(
        &wasm_tools,
        &wat,
        &component,
        "(component\n  (core module $math\n    (func (export \"add\") (param i32 i32) (result i32) local.get 0 local.get 1 i32.add))\n  (core instance $instance (instantiate $math))\n  (func (export \"add\") (param \"left\" u32) (param \"right\" u32) (result u32)\n    (canon lift (core func $instance \"add\")))\n)\n",
        "the mixed-tier WASM component",
    );
    std::fs::write(
        component_package.join("nestpkg.nvpm"),
        "package:\n    name: math\n    version: 1.0.0\n    integration:\n        artifacts:\n            any:\n                path: component.wasm\n        descriptor:\n            kind: wit\n            file: wit/world.wit\n            world: math\n            package: test:math/1.0.0\n",
    )
    .unwrap();

    std::fs::write(
        foreign.join("nestpkg.nvpm"),
        "package:\n    name: jscheck\n    version: 1.0.0\n    integration:\n        descriptor:\n            kind: foreign-runtime\n            runtime: node\n            version: 24.23.0\n            entrypoint: index.js\n            bindings: bindings.json\n",
    )
    .unwrap();
    std::fs::write(
        foreign.join("index.js"),
        r"module.exports = { valid: (version) => /^\d+\.\d+\.\d+$/.test(version) };",
    )
    .unwrap();
    std::fs::write(
        foreign.join("bindings.json"),
        r#"{"version":1,"functions":[{"name":"valid","export":"valid","parameters":[{"name":"version","ty":"string"}],"returns":"bool"}]}"#,
    )
    .unwrap();

    let dependencies = [
        ("base", "deps/base", "native", false),
        ("cverify", "deps/cverify", "c-shim", false),
        ("cppcheck", "deps/cppcheck", "cxx-shim", false),
        ("math", "deps/math", "wasm-component", false),
        ("jscheck", "deps/jscheck", "foreign-runtime", true),
    ];
    let mut manifest_text =
        String::from("package:\n    name: app\n    version: 1.0.0\ndependencies:\n");
    for (name, relative, tier, opt_in) in dependencies {
        manifest_text.push_str(&format!(
            "    {name}:\n        version: =1.0.0\n        tier: {tier}\n        path: {relative}\n"
        ));
        if opt_in {
            manifest_text.push_str("        opt_in: true\n");
        }
        let provider_manifest =
            std::fs::read_to_string(project.join(relative).join("nestpkg.nvpm")).unwrap();
        let provider_manifest = nestpkg::parse_manifest(&provider_manifest)
            .expect("parse mixed-tier provider manifest");
        if let Some(integration) = provider_manifest.package.integration {
            manifest_text.push_str(&nestpkg::render_integration(&integration, 8));
        }
    }
    std::fs::write(project.join("nestpkg.nvpm"), &manifest_text).unwrap();
    let manifest = nestpkg::parse_manifest(&manifest_text).expect("parse mixed-tier manifest");
    let lock = nestpkg::Lockfile {
        lock_version: 1,
        packages: manifest
            .dependencies
            .iter()
            .map(|dependency| nestpkg::LockedPackage {
                name: dependency.name.clone(),
                version: nestpkg::SemVer::parse("1.0.0", 0).unwrap(),
                source: dependency.source.clone(),
                content: None,
                tier: dependency.tier,
                signed_by: None,
                experimental: dependency.experimental,
                opt_in: dependency.opt_in,
                integration: dependency.integration.clone(),
            })
            .collect(),
    };
    std::fs::write(
        project.join("nestpkg.lock"),
        nestpkg::serialize_lockfile(&lock),
    )
    .unwrap();

    std::fs::write(
        project.join("main.nv"),
        concat!(
            "import base::main as base\n\n",
            "extern \"C\" fn verify(value: Int32) -> Unit\n\n",
            "fn check_foreign():\n",
            "    match noct_foreign_jscheck_valid(\"1.2.3\"):\n",
            "        Ok(value):\n",
            "            if value:\n",
            "                print(\"foreign-ok\")\n",
            "            else:\n",
            "                print(\"foreign-bad\")\n",
            "        Err(error):\n",
            "            print(\"{error}\")\n\n",
            "fn main():\n",
            "    let baseline = base.answer()\n",
            "    print(\"{baseline}\")\n",
            "    unsafe:\n",
            "        verify(42)\n",
            "        noct_cxx_cppcheck_check(42)\n",
            "        let sum = noct_wasm_math_add(40, 2)\n",
            "        print(\"{sum}\")\n",
            "    check_foreign()\n",
        ),
    )
    .unwrap();

    let executable = project.join(if cfg!(windows) { "app.exe" } else { "app" });
    let mut build_command = Command::new(env!("CARGO_BIN_EXE_noct"));
    build_command
        .args([
            "build",
            "main.nv",
            "--backend",
            "cranelift",
            "--frozen",
            "--offline",
        ])
        .arg("-o")
        .arg(&executable)
        .current_dir(project)
        .env("NOCT_STORE", &store)
        .env("CXX", &cxx);
    if let Some(path) = &cxx_path {
        build_command.env("PATH", path);
    }
    if cfg!(target_os = "linux") {
        build_command.env("NOCT_CXX_SHIM_ASAN", "1");
    }
    let build = run(
        &mut build_command,
        "build the mixed-tier frozen offline application",
    );
    assert!(
        build.status.success(),
        "mixed-tier frozen/offline build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let runtime_bytes = tree_size(&project.join("noct_modules/jscheck"));
    let executable_bytes = std::fs::metadata(&executable)
        .expect("read mixed-tier executable size")
        .len();
    let started = Instant::now();
    let mut execution_command = Command::new(&executable);
    if let Some(path) = &cxx_path {
        execution_command.env("PATH", path);
    }
    let execution = run(
        &mut execution_command,
        "run the mixed-tier packaged application",
    );
    let cold_start = started.elapsed();
    assert!(
        execution.status.success(),
        "mixed-tier execution failed with {}:\nstdout:\n{}\nstderr:\n{}",
        execution.status,
        String::from_utf8_lossy(&execution.stdout),
        String::from_utf8_lossy(&execution.stderr)
    );
    let output = String::from_utf8_lossy(&execution.stdout);
    assert_eq!(
        output, "4242foreign-ok",
        "mixed-tier calls returned unexpected output"
    );
    eprintln!(
        "mixed-tier evidence: cold_run_ms={} executable_bytes={} foreign_runtime_bytes={runtime_bytes}",
        cold_start.as_millis(),
        executable_bytes
    );

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        let wrong_node = project.join("wrong-node");
        std::fs::write(&wrong_node, "#!/bin/sh\nprintf 'v0.0.0\\n'\n").unwrap();
        let mut permissions = std::fs::metadata(&wrong_node).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&wrong_node, permissions).unwrap();
        let wrong_version = run(
            Command::new(&executable).env("NOCT_NODE", &wrong_node),
            "reject a mismatched Node version",
        );
        let output = String::from_utf8_lossy(&wrong_version.stdout);
        assert!(
            wrong_version.status.success()
                && output.contains("foreign-runtime requires Node v24.23.0"),
            "wrong Node version was not surfaced by the foreign binding:\n{output}"
        );
    }

    let audit = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .arg("audit")
            .current_dir(project)
            .env("NOCT_STORE", &store),
        "audit the mixed-tier lock",
    );
    assert!(
        audit.status.success(),
        "mixed-tier audit failed:\n{}",
        String::from_utf8_lossy(&audit.stderr)
    );
    let audit_output = String::from_utf8_lossy(&audit.stdout);
    for tier in [
        "native",
        "c-shim",
        "cxx-shim",
        "wasm-component",
        "foreign-runtime",
    ] {
        assert!(
            audit_output.contains(tier),
            "audit omitted tier `{tier}`:\n{audit_output}"
        );
    }
    let docs = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args(["doc", "main.nv"])
            .current_dir(project)
            .env("NOCT_STORE", &store),
        "document the mixed-tier lock",
    );
    assert!(
        docs.status.success(),
        "mixed-tier documentation failed:\n{}",
        String::from_utf8_lossy(&docs.stderr)
    );
    let docs_output = String::from_utf8_lossy(&docs.stdout);
    assert!(
        docs_output.contains("foreign-runtime (outside default trust)")
            && docs_output.contains("opt_in yes"),
        "documentation omitted foreign-runtime trust metadata:\n{docs_output}"
    );
    assert!(
        std::fs::read_dir(&store)
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(true),
        "offline mixed-tier build unexpectedly populated its isolated store"
    );

    let manifest_path = project.join("nestpkg.nvpm");
    let original_manifest = std::fs::read_to_string(&manifest_path).unwrap();
    let drifted = original_manifest.replacen("version: =1.0.0", "version: =1.0.1", 1);
    assert_ne!(
        drifted, original_manifest,
        "test requires a locked dependency version"
    );
    std::fs::write(&manifest_path, drifted).unwrap();
    let drift = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args(["build", "main.nv", "--frozen", "--offline"])
            .current_dir(project)
            .env("NOCT_STORE", &store),
        "reject mixed-tier lock drift",
    );
    assert!(
        !drift.status.success() && String::from_utf8_lossy(&drift.stderr).contains("lock"),
        "frozen mixed-tier build accepted manifest/lock drift:\n{}",
        String::from_utf8_lossy(&drift.stderr)
    );

    std::fs::write(&manifest_path, original_manifest).unwrap();
    std::fs::write(
        foreign.join("bindings.json"),
        r#"{"version":2,"functions":[]}"#,
    )
    .unwrap();
    let invalid_bindings = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args(["build", "main.nv", "--frozen", "--offline"])
            .current_dir(project)
            .env("NOCT_STORE", &store),
        "reject a malformed mixed-tier provider binding",
    );
    assert!(
        !invalid_bindings.status.success()
            && String::from_utf8_lossy(&invalid_bindings.stderr)
                .contains("unsupported foreign-runtime bindings version 2"),
        "mixed-tier build accepted an unsupported binding schema:\n{}",
        String::from_utf8_lossy(&invalid_bindings.stderr)
    );
}

#[test]
fn native_build_generates_compiles_and_executes_a_packaged_cxx_shim() {
    let rustc = rustc();
    let target_output = run(&mut Command::new(&rustc).arg("-vV"), "query rustc target");
    let target_info = String::from_utf8_lossy(&target_output.stdout);
    let host = target_info
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .expect("rustc host target");
    let cxx = std::env::var_os("CXX").unwrap_or_else(|| {
        if host.contains("msvc") {
            "cl".into()
        } else {
            "c++".into()
        }
    });
    let compiler_name = PathBuf::from(&cxx)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut compiler_check = Command::new(&cxx);
    compiler_check.arg(if compiler_name == "cl" || compiler_name == "cl.exe" {
        "/?"
    } else {
        "--version"
    });
    if compiler_check.output().is_err() {
        if std::env::var("NOCT_REQUIRE_CXX_SHIM_TEST")
            .map(|value| value == "1")
            .unwrap_or(false)
        {
            panic!("required packaged C++ execution cannot run: C++ compiler is unavailable");
        }
        eprintln!("skipping packaged C++ execution: C++ compiler is unavailable");
        return;
    }

    let scratch = Scratch::new();
    let project = &scratch.0;
    let dependency = project.join("deps").join("verify");
    std::fs::create_dir_all(dependency.join("include")).unwrap();
    std::fs::create_dir_all(dependency.join("src")).unwrap();
    std::fs::write(
        project.join("nestpkg.nvpm"),
        "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    verify:\n        version: =1.0.0\n        tier: cxx-shim\n        path: deps/verify\n",
    )
    .unwrap();
    std::fs::write(
        dependency.join("nestpkg.nvpm"),
        "package:\n    name: verify\n    version: 1.0.0\n    integration:\n        descriptor:\n            kind: c-headers\n            headers:\n                - include/verify.hpp\n            bindings: bindings.json\n        build:\n            kind: cxx-shim\n            inputs:\n                - src/verify.cpp\n",
    )
    .unwrap();
    std::fs::write(
        dependency.join("bindings.json"),
        r#"{"version":1,"library":"verify","headers":["include/verify.hpp"],"functions":[{"name":"verify","cpp_name":"verify::check","parameters":[{"name":"value","ty":"i32"}],"returns":"i32"}]}"#,
    )
    .unwrap();
    std::fs::write(
        dependency.join("include").join("verify.hpp"),
        "#pragma once\nnamespace verify { int check(int value); }\n",
    )
    .unwrap();
    std::fs::write(
        dependency.join("src").join("verify.cpp"),
        "#include <cstdlib>\n#include \"include/verify.hpp\"\nnamespace verify { int check(int value) { if (value != 42) std::abort(); return value; } }\n",
    )
    .unwrap();
    std::fs::write(
        project.join("main.nv"),
        "fn main():\n    unsafe:\n        noct_cxx_verify_verify(42)\n",
    )
    .unwrap();

    let executable = project.join(if cfg!(windows) { "app.exe" } else { "app" });
    let mut build_command = Command::new(env!("CARGO_BIN_EXE_noct"));
    build_command
        .arg("build")
        .arg("main.nv")
        .arg("--backend")
        .arg("cranelift")
        .arg("-o")
        .arg(&executable)
        .current_dir(project)
        .env("CXX", cxx);
    if cfg!(target_os = "linux") {
        build_command.env("NOCT_CXX_SHIM_ASAN", "1");
    }
    let build = run(&mut build_command, "build the packaged C++ shim");
    assert!(
        build.status.success(),
        "package build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let execution = run(&mut Command::new(&executable), "run the packaged C++ shim");
    assert!(
        execution.status.success(),
        "C++ shim executable failed: {:?}",
        execution.status
    );
}

#[test]
fn native_build_executes_a_packaged_wasm_component_through_wit_bindings() {
    let wasm_tools = std::env::var_os("WASM_TOOLS").unwrap_or_else(|| "wasm-tools".into());
    let mut version_check = Command::new(&wasm_tools);
    version_check.arg("--version");
    let required = std::env::var("NOCT_REQUIRE_WASM_COMPONENT_TEST")
        .map(|value| value == "1")
        .unwrap_or(false);
    let version = match version_check.output() {
        Ok(output) => output,
        Err(error) if required => {
            panic!("required packaged WASM execution cannot run: {error}");
        }
        Err(_) => {
            eprintln!("skipping packaged WASM execution: wasm-tools is unavailable");
            return;
        }
    };
    assert!(
        version.status.success(),
        "wasm-tools --version failed:\n{}",
        String::from_utf8_lossy(&version.stderr)
    );
    if required {
        let version_text = format!(
            "{}{}",
            String::from_utf8_lossy(&version.stdout),
            String::from_utf8_lossy(&version.stderr)
        );
        assert!(
            version_text.contains("1.264.0"),
            "required wasm-tools version 1.264.0, got:\n{version_text}"
        );
    }

    let scratch = Scratch::new();
    let project = &scratch.0;
    let dependency = project.join("deps").join("math");
    std::fs::create_dir_all(dependency.join("wit")).unwrap();
    let upstream_component = std::env::var_os("NOCT_WASM_COMPONENT_FIXTURE_WAT").map(PathBuf::from);
    let wit_integer = if upstream_component.is_some() {
        "s32"
    } else {
        "u32"
    };
    std::fs::write(
        dependency.join("wit").join("world.wit"),
        format!(
            "package test:math@1.0.0;\nworld math {{\n    export add: func(left: {wit_integer}, right: {wit_integer}) -> {wit_integer};\n}}\n"
        ),
    )
    .unwrap();
    let wat = dependency.join("component.wat");
    let component = dependency.join("component.wasm");
    let component_source = match upstream_component {
        Some(path) => std::fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!(
                "cannot read independently maintained component fixture {}: {error}",
                path.display()
            )
        }),
        None => "(component\n  (core module $math\n    (func (export \"add\") (param i32 i32) (result i32) local.get 0 local.get 1 i32.add))\n  (core instance $instance (instantiate $math))\n  (func (export \"add\") (param \"left\" u32) (param \"right\" u32) (result u32)\n    (canon lift (core func $instance \"add\")))\n)\n"
            .to_string(),
    };
    assemble_component(
        &wasm_tools,
        &wat,
        &component,
        &component_source,
        "the valid WASM component fixture",
    );

    std::fs::write(
        project.join("nestpkg.nvpm"),
        "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    math:\n        version: =1.0.0\n        tier: wasm-component\n        path: deps/math\n",
    )
    .unwrap();
    std::fs::write(
        dependency.join("nestpkg.nvpm"),
        "package:\n    name: math\n    version: 1.0.0\n    integration:\n        artifacts:\n            any:\n                path: component.wasm\n        descriptor:\n            kind: wit\n            file: wit/world.wit\n            world: math\n            package: test:math/1.0.0\n",
    )
    .unwrap();
    std::fs::write(
        project.join("main.nv"),
        "fn main():\n    unsafe:\n        let first = noct_wasm_math_add(40, 2)\n        let second = noct_wasm_math_add(1, 2)\n        print(\"{first}{second}\")\n",
    )
    .unwrap();

    let nir_path = project.join("component.nvir");
    let nir = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .arg("build")
            .arg(format!("--emit-nir={}", nir_path.display()))
            .arg("main.nv")
            .current_dir(project),
        "emit NIR with generated WASM bindings",
    );
    assert!(
        nir.status.success(),
        "WASM binding NIR emission failed:\n{}",
        String::from_utf8_lossy(&nir.stderr)
    );
    assert!(nir_path.is_file(), "NIR output was not written");

    let executable = project.join(if cfg!(windows) { "app.exe" } else { "app" });
    let build = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .arg("build")
            .arg("main.nv")
            .arg("--backend")
            .arg("cranelift")
            .arg("-o")
            .arg(&executable)
            .current_dir(project),
        "build the packaged WASM component",
    );
    assert!(
        build.status.success(),
        "WASM package build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(
        project.join("noct_component_math.wasm").is_file(),
        "component artifact was not staged beside the executable"
    );

    let execution = run(
        &mut Command::new(&executable),
        "run the packaged WASM component",
    );
    assert!(
        execution.status.success(),
        "WASM component executable failed: {:?}",
        execution.status
    );
    assert_eq!(
        String::from_utf8_lossy(&execution.stdout).trim(),
        "423",
        "repeated WASM component calls returned the wrong scalar values"
    );

    let staged_component = project.join("noct_component_math.wasm");
    assemble_component(
        &wasm_tools,
        &wat,
        &staged_component,
        "(component\n  (core module $math\n    (func (export \"subtract\") (param i32 i32) (result i32) local.get 0 local.get 1 i32.sub))\n  (core instance $instance (instantiate $math))\n  (func (export \"subtract\") (param \"left\" u32) (param \"right\" u32) (result u32)\n    (canon lift (core func $instance \"subtract\")))\n)\n",
        "the component with a mismatched export",
    );
    let missing_export = run(
        &mut Command::new(&executable),
        "run the component with a mismatched export",
    );
    let missing_export_stderr = String::from_utf8_lossy(&missing_export.stderr);
    assert!(
        !missing_export.status.success()
            && missing_export_stderr.contains("does not export function `add`"),
        "a missing WIT export must fail before invocation; got:\n{missing_export_stderr}"
    );

    assemble_component(
        &wasm_tools,
        &wat,
        &staged_component,
        "(component\n  (core module $math\n    (func (export \"add\") (param i64 i64) (result i64) unreachable))\n  (core instance $instance (instantiate $math))\n  (func (export \"add\") (param \"left\" u64) (param \"right\" u64) (result u64)\n    (canon lift (core func $instance \"add\")))\n)\n",
        "the component with a mismatched signature",
    );
    let signature_mismatch = run(
        &mut Command::new(&executable),
        "run the component with a mismatched signature",
    );
    let signature_mismatch_stderr = String::from_utf8_lossy(&signature_mismatch.stderr);
    assert!(
        !signature_mismatch.status.success()
            && signature_mismatch_stderr.contains("WASM component call `add` failed"),
        "a WIT/component signature mismatch must fail clearly; got:\n{signature_mismatch_stderr}"
    );
    assert!(
        !signature_mismatch_stderr.contains("unreachable"),
        "the mismatched component function was invoked before signature rejection:\n{signature_mismatch_stderr}"
    );
}
