use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

const REGISTRY_SEED: [u8; 32] = [0x51; 32];
const REGISTRY_KEY_ID: &str = "key:m7fixture";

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

fn signed_index(
    base: &Path,
    name: &str,
    version: &str,
    manifest: &str,
    files: &[(&str, &str)],
) -> PathBuf {
    let root = base.join("signed-index");
    let signing_key = SigningKey::from_bytes(&REGISTRY_SEED);
    write_index_key(&root, &signing_key);
    add_signed_index_package(&root, &signing_key, name, version, manifest, files);
    root
}

fn write_index_key(root: &Path, signing_key: &SigningKey) {
    std::fs::create_dir_all(root.join("_keys")).unwrap();
    std::fs::write(
        root.join("_keys").join(format!("{REGISTRY_KEY_ID}.pub")),
        encode_hex(&signing_key.verifying_key().to_bytes()),
    )
    .unwrap();
}

fn add_signed_index_package(
    root: &Path,
    signing_key: &SigningKey,
    name: &str,
    version: &str,
    manifest: &str,
    files: &[(&str, &str)],
) {
    let files = files
        .iter()
        .map(|(path, contents)| ((*path).to_string(), contents.as_bytes().to_vec()))
        .collect::<Vec<_>>();
    add_signed_index_package_bytes(root, signing_key, name, version, manifest, &files);
}

fn add_signed_index_package_bytes(
    root: &Path,
    signing_key: &SigningKey,
    name: &str,
    version: &str,
    manifest: &str,
    files: &[(String, Vec<u8>)],
) {
    let package_dir = root.join(name).join(version);
    std::fs::create_dir_all(&package_dir).unwrap();
    std::fs::write(package_dir.join("manifest.nvpm"), manifest).unwrap();
    let mut archive = Vec::new();
    for (path, contents) in files {
        archive.extend_from_slice(&(path.len() as u32).to_le_bytes());
        archive.extend_from_slice(path.as_bytes());
        archive.extend_from_slice(&(contents.len() as u64).to_le_bytes());
        archive.extend_from_slice(contents);
    }
    let hash = format!(
        "sha256:{}",
        Sha256::digest(&archive)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    let payload = format!("noctivue-publish-v1:{name}@{version}:{hash}");
    let signature = signing_key.sign(payload.as_bytes());
    std::fs::write(package_dir.join("pkg.bin"), archive).unwrap();
    std::fs::write(package_dir.join("pkg.hash"), format!("{hash}\n")).unwrap();
    std::fs::write(
        package_dir.join("pkg.sig"),
        format!("{}\n", encode_hex(&signature.to_bytes())),
    )
    .unwrap();
    std::fs::write(package_dir.join("pkg.key"), format!("{REGISTRY_KEY_ID}\n")).unwrap();
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn read_pinned_file(path: &Path, expected_hash: &str, description: &str) -> Vec<u8> {
    let bytes = std::fs::read(path)
        .unwrap_or_else(|error| panic!("cannot read {description} at {}: {error}", path.display()));
    let actual_hash = sha256_hex(&bytes);
    assert_eq!(
        actual_hash, expected_hash,
        "pinned {description} content changed"
    );
    bytes
}

fn collect_package_files(prefix: &str, root: &Path) -> Vec<(String, Vec<u8>)> {
    fn visit(root: &Path, directory: &Path, prefix: &str, files: &mut Vec<(String, Vec<u8>)>) {
        let mut entries = std::fs::read_dir(directory)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", directory.display()))
            .map(|entry| entry.unwrap())
            .collect::<Vec<_>>();
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                visit(root, &path, prefix, files);
            } else if entry.file_type().unwrap().is_file() {
                let relative = path.strip_prefix(root).unwrap().to_string_lossy();
                let archive_path = format!("{prefix}/{}", relative.replace('\\', "/"));
                files.push((
                    archive_path,
                    std::fs::read(&path).unwrap_or_else(|error| {
                        panic!("cannot read package file {}: {error}", path.display())
                    }),
                ));
            }
        }
    }

    let mut files = Vec::new();
    visit(root, root, prefix, &mut files);
    files
}

fn snapshot_files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn visit(root: &Path, directory: &Path, files: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                visit(root, &path, files);
            } else {
                files.insert(
                    path.strip_prefix(root).unwrap().to_path_buf(),
                    std::fs::read(path).unwrap(),
                );
            }
        }
    }

    let mut files = BTreeMap::new();
    if root.exists() {
        visit(root, root, &mut files);
    }
    files
}

fn set_dependency_artifact_target(project: &Path, name: &str, target: &str) {
    let manifest_path = project.join("nestpkg.nvpm");
    let mut manifest = nestpkg::parse_manifest(&std::fs::read_to_string(&manifest_path).unwrap())
        .expect("parse mixed-tier manifest for artifact mutation");
    let dependency = manifest
        .dependencies
        .iter_mut()
        .find(|dependency| dependency.name == name)
        .expect("find artifact dependency");
    dependency
        .integration
        .as_mut()
        .expect("artifact dependency has integration metadata")
        .artifacts[0]
        .target = target.to_string();
    std::fs::write(manifest_path, nestpkg::serialize_manifest(&manifest)).unwrap();

    let lock_path = project.join("nestpkg.lock");
    let mut lock = nestpkg::parse_lockfile(&std::fs::read_to_string(&lock_path).unwrap())
        .expect("parse mixed-tier lock for artifact mutation");
    let package = lock
        .packages
        .iter_mut()
        .find(|package| package.name == name)
        .expect("find locked artifact package");
    package
        .integration
        .as_mut()
        .expect("locked artifact package has integration metadata")
        .artifacts[0]
        .target = target.to_string();
    std::fs::write(lock_path, nestpkg::serialize_lockfile(&lock)).unwrap();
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
            .args([
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
                "--no-bin-links",
            ])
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
fn native_build_calls_pinned_upstream_providers_through_signed_index_when_required() {
    if std::env::var("NOCT_REQUIRE_UPSTREAM_PROVIDERS").as_deref() != Ok("1") {
        return;
    }

    const CJSON_COMMIT: &str = "acc76239bee01d8e9c858ae2cab296704e52d916";
    const CJSON_C_SHA256: &str = "75c51de8fa40ac9d7a99319c6330719bd692eb81c0a869265f3d4c682533f9b9";
    const CJSON_H_SHA256: &str = "0578cc29132912edbc88f83207a8fc76e5db3db0605497e909a9384ef3cc474b";
    const NLOHMANN_COMMIT: &str = "55f93686c01528224f448c19128836e7df245f72";
    const NLOHMANN_HEADER_SHA256: &str =
        "f2e1f3cac4e48fa851d6986291e4bd5b384d87f92c175d8b126cbd91580289cc";
    const VCPKG_BASELINE: &str = "db20020a4860fff83f4345c0f67f24eba553b7d7";
    const SEMVER_INTEGRITY: &str =
        "sha512-RF0Fw+rO5AMf9MAyaRXI4AV0Ulj5lMHqVxxdSgiVbixSCXoEmmX/jk0CuJw4+3SqroYO9VoUh+HcuJivvtJemA==";

    let cjson_c = std::env::var_os("NOCT_UPSTREAM_CJSON_C")
        .map(PathBuf::from)
        .expect("NOCT_UPSTREAM_CJSON_C must point to the pinned cJSON.c source");
    let cjson_h = std::env::var_os("NOCT_UPSTREAM_CJSON_H")
        .map(PathBuf::from)
        .expect("NOCT_UPSTREAM_CJSON_H must point to the pinned cJSON.h header");
    let nlohmann_header = std::env::var_os("NOCT_UPSTREAM_NLOHMANN_JSON_HPP")
        .map(PathBuf::from)
        .expect("NOCT_UPSTREAM_NLOHMANN_JSON_HPP must point to the pinned json.hpp");
    let component_wat = std::env::var_os("NOCT_WASM_COMPONENT_FIXTURE_WAT")
        .map(PathBuf::from)
        .expect("NOCT_WASM_COMPONENT_FIXTURE_WAT must point to the pinned upstream component");
    let cjson_c_bytes = read_pinned_file(&cjson_c, CJSON_C_SHA256, "upstream cJSON.c");
    let cjson_h_bytes = read_pinned_file(&cjson_h, CJSON_H_SHA256, "upstream cJSON.h");
    let nlohmann_bytes = read_pinned_file(
        &nlohmann_header,
        NLOHMANN_HEADER_SHA256,
        "upstream nlohmann/json.hpp",
    );
    let component_bytes =
        std::fs::read(&component_wat).expect("read pinned upstream WASM component");

    let scratch = Scratch::new();
    let project = &scratch.0;
    let index = project.join("signed-index");
    let signing_key = SigningKey::from_bytes(&REGISTRY_SEED);
    write_index_key(&index, &signing_key);
    std::fs::create_dir_all(project.join("keys")).unwrap();
    std::fs::create_dir_all(project.join("downloads")).unwrap();
    std::fs::write(
        project.join("nestpkg.nvpm"),
        "package:\n    name: upstream_acceptance\n    version: 1.0.0\n",
    )
    .unwrap();

    let rustc_info = run(
        &mut Command::new(rustc()).arg("-vV"),
        "query Rust host target",
    );
    assert!(
        rustc_info.status.success(),
        "rustc -vV failed:\n{}",
        String::from_utf8_lossy(&rustc_info.stderr)
    );
    let rustc_info = String::from_utf8_lossy(&rustc_info.stdout);
    let host = rustc_info
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .expect("rustc host target");

    let cjson_package = project.join("cjson-provider");
    std::fs::create_dir_all(cjson_package.join("src")).unwrap();
    std::fs::create_dir_all(cjson_package.join("include")).unwrap();
    std::fs::create_dir_all(cjson_package.join("lib")).unwrap();
    std::fs::write(cjson_package.join("src/cJSON.c"), &cjson_c_bytes).unwrap();
    std::fs::write(cjson_package.join("include/cJSON.h"), &cjson_h_bytes).unwrap();
    std::fs::write(
        cjson_package.join("src/probe.c"),
        "#include \"cJSON.c\"\n\
         int noct_cjson_answer_is_42(void) {\n\
             cJSON *root = cJSON_Parse(\"{\\\"answer\\\":42}\");\n\
             int valid = 0;\n\
             if (root != NULL) {\n\
                 cJSON *answer = cJSON_GetObjectItemCaseSensitive(root, \"answer\");\n\
                 valid = cJSON_IsNumber(answer) && answer->valueint == 42;\n\
             }\n\
             cJSON_Delete(root);\n\
             return valid;\n\
         }\n",
    )
    .unwrap();
    let object_extension = if host.contains("windows") { "obj" } else { "o" };
    let object_path = cjson_package.join(format!("lib/cjson.{object_extension}"));
    let cc = std::env::var_os("CC").unwrap_or_else(|| {
        if host.contains("msvc") {
            std::env::var_os("CXX").unwrap_or_else(|| "cl".into())
        } else {
            "cc".into()
        }
    });
    let cc_name = PathBuf::from(&cc)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut compile_c = Command::new(&cc);
    if cc_name == "cl" || cc_name == "cl.exe" {
        compile_c
            .arg("/nologo")
            .arg("/c")
            .arg(cjson_package.join("src/probe.c"))
            .arg(format!("/I{}", cjson_package.join("include").display()))
            .arg(format!("/Fo{}", object_path.display()));
    } else {
        compile_c
            .arg("-std=c99")
            .arg("-c")
            .arg(cjson_package.join("src/probe.c"))
            .arg("-I")
            .arg(cjson_package.join("include"))
            .arg("-o")
            .arg(&object_path);
    }
    let compile_c = run(&mut compile_c, "compile the pinned upstream cJSON provider");
    assert!(
        compile_c.status.success(),
        "upstream cJSON provider compilation failed:\n{}",
        String::from_utf8_lossy(&compile_c.stderr)
    );
    let cjson_manifest = format!(
        "package:\n    name: cjsonupstream\n    version: 1.7.18\n    integration:\n        artifacts:\n            {host}:\n                path: lib/cjson.{object_extension}\n        descriptor:\n            kind: c-headers\n            headers:\n                - include/cJSON.h\n        provenance:\n            record: provenance.json\n            origin: https://github.com/microsoft/vcpkg/tree/{VCPKG_BASELINE}/ports/cjson\n            key_id: {REGISTRY_KEY_ID}\n"
    );
    let cjson_provenance = format!(
        "{{\"registry\":\"https://github.com/microsoft/vcpkg/tree/{VCPKG_BASELINE}/ports/cjson\",\"package\":\"cjson\",\"version\":\"1.7.18\",\"baseline\":\"{VCPKG_BASELINE}\",\"source\":\"https://github.com/DaveGamble/cJSON/tree/{CJSON_COMMIT}\",\"files\":{{\"cJSON.c\":\"sha256:{CJSON_C_SHA256}\",\"cJSON.h\":\"sha256:{CJSON_H_SHA256}\"}}}}\n"
    );
    let cjson_files = vec![
        (
            format!("lib/cjson.{object_extension}"),
            std::fs::read(&object_path).unwrap(),
        ),
        ("src/cJSON.c".to_string(), cjson_c_bytes.clone()),
        (
            "src/probe.c".to_string(),
            std::fs::read(cjson_package.join("src/probe.c")).unwrap(),
        ),
        ("include/cJSON.h".to_string(), cjson_h_bytes.clone()),
        ("provenance.json".to_string(), cjson_provenance.into_bytes()),
    ];
    add_signed_index_package_bytes(
        &index,
        &signing_key,
        "cjsonupstream",
        "1.7.18",
        &cjson_manifest,
        &cjson_files,
    );

    let nlohmann_package = project.join("nlohmann-provider");
    std::fs::create_dir_all(nlohmann_package.join("include/nlohmann")).unwrap();
    std::fs::create_dir_all(nlohmann_package.join("src")).unwrap();
    std::fs::write(
        nlohmann_package.join("include/nlohmann/json.hpp"),
        &nlohmann_bytes,
    )
    .unwrap();
    std::fs::write(
        nlohmann_package.join("include/check.hpp"),
        "#pragma once\n#include \"include/nlohmann/json.hpp\"\nnamespace upstream_json { int answer(); }\n",
    )
    .unwrap();
    std::fs::write(
        nlohmann_package.join("src/check.cpp"),
        r##"#include "include/check.hpp"
namespace upstream_json {
int answer() {
    const auto value = nlohmann::json::parse(R"({"answer":42})");
    return value.at("answer").get<int>();
}
}
"##,
    )
    .unwrap();
    let nlohmann_manifest = format!(
        "package:\n    name: nlohmannjson\n    version: 3.12.0\n    integration:\n        descriptor:\n            kind: c-headers\n            headers:\n                - include/check.hpp\n                - include/nlohmann/json.hpp\n            bindings: bindings.json\n        build:\n            kind: cxx-shim\n            inputs:\n                - src/check.cpp\n        provenance:\n            record: provenance.json\n            origin: https://github.com/microsoft/vcpkg/tree/{VCPKG_BASELINE}/ports/nlohmann-json\n            key_id: {REGISTRY_KEY_ID}\n"
    );
    let nlohmann_files = vec![
        (
            "include/check.hpp".to_string(),
            std::fs::read(nlohmann_package.join("include/check.hpp")).unwrap(),
        ),
        (
            "include/nlohmann/json.hpp".to_string(),
            nlohmann_bytes.clone(),
        ),
        (
            "src/check.cpp".to_string(),
            std::fs::read(nlohmann_package.join("src/check.cpp")).unwrap(),
        ),
        (
            "bindings.json".to_string(),
            br#"{"version":1,"library":"nlohmannjson","headers":["include/check.hpp","include/nlohmann/json.hpp"],"functions":[{"name":"answer","cpp_name":"upstream_json::answer","parameters":[],"returns":"i32"}]}"#.to_vec(),
        ),
        (
            "provenance.json".to_string(),
            format!(
                "{{\"registry\":\"https://github.com/microsoft/vcpkg/tree/{VCPKG_BASELINE}/ports/nlohmann-json\",\"package\":\"nlohmann-json\",\"version\":\"3.12.0\",\"port_version\":2,\"baseline\":\"{VCPKG_BASELINE}\",\"source\":\"https://github.com/nlohmann/json/tree/{NLOHMANN_COMMIT}\",\"files\":{{\"single_include/nlohmann/json.hpp\":\"sha256:{NLOHMANN_HEADER_SHA256}\"}},\"patches\":[\"fix-4736_char8_t.patch\",\"fix-4742_std_optional.patch\"]}}\n"
            )
            .into_bytes(),
        ),
    ];
    add_signed_index_package_bytes(
        &index,
        &signing_key,
        "nlohmannjson",
        "3.12.0",
        &nlohmann_manifest,
        &nlohmann_files,
    );

    let wasm_tools = std::env::var_os("WASM_TOOLS").unwrap_or_else(|| "wasm-tools".into());
    let component_package = project.join("wasm-provider");
    std::fs::create_dir_all(component_package.join("wit")).unwrap();
    let wat_path = component_package.join("component.wat");
    let wasm_path = component_package.join("component.wasm");
    std::fs::write(&wat_path, &component_bytes).unwrap();
    assemble_component(
        &wasm_tools,
        &wat_path,
        &wasm_path,
        std::str::from_utf8(&component_bytes).expect("upstream component WAT is UTF-8"),
        "the pinned upstream WASM component provider",
    );
    let wit = "package test:math@1.0.0;\nworld math {\n    export add: func(left: s32, right: s32) -> s32;\n}\n";
    std::fs::write(component_package.join("wit/world.wit"), wit).unwrap();
    let wasm_manifest = format!(
        "package:\n    name: upstreammath\n    version: 1.0.0\n    integration:\n        artifacts:\n            any:\n                path: component.wasm\n        descriptor:\n            kind: wit\n            file: wit/world.wit\n            world: math\n            package: test:math/1.0.0\n        provenance:\n            record: provenance.json\n            origin: https://github.com/bytecodealliance/wasmtime-rb/commit/8e6630334394736edf5e50e1fbb0529542ee6967\n            key_id: {REGISTRY_KEY_ID}\n"
    );
    let wasm_files = vec![
        ("component.wasm".to_string(), std::fs::read(&wasm_path).unwrap()),
        ("component.wat".to_string(), component_bytes.clone()),
        ("wit/world.wit".to_string(), wit.as_bytes().to_vec()),
        (
            "provenance.json".to_string(),
            b"{\"source\":\"https://github.com/bytecodealliance/wasmtime-rb\",\"commit\":\"8e6630334394736edf5e50e1fbb0529542ee6967\"}\n".to_vec(),
        ),
    ];
    add_signed_index_package_bytes(
        &index,
        &signing_key,
        "upstreammath",
        "1.0.0",
        &wasm_manifest,
        &wasm_files,
    );

    let npm_metadata = run(
        npm().args(["view", "semver@7.7.2", "dist.integrity", "--json"]),
        "read the pinned npm semver integrity",
    );
    assert!(
        npm_metadata.status.success(),
        "npm could not read semver@7.7.2 metadata:\n{}",
        String::from_utf8_lossy(&npm_metadata.stderr)
    );
    let npm_integrity: String =
        serde_json::from_slice(&npm_metadata.stdout).expect("npm integrity JSON");
    assert_eq!(npm_integrity, SEMVER_INTEGRITY);
    let packed = run(
        npm()
            .arg("pack")
            .arg("semver@7.7.2")
            .arg("--json")
            .arg("--pack-destination")
            .arg(project.join("downloads")),
        "download the pinned npm semver package",
    );
    assert!(
        packed.status.success(),
        "npm could not pack semver@7.7.2:\n{}",
        String::from_utf8_lossy(&packed.stderr)
    );
    let packed_json: serde_json::Value =
        serde_json::from_slice(&packed.stdout).expect("npm pack JSON output");
    let packed_package = packed_json
        .as_array()
        .and_then(|packages| packages.first())
        .expect("npm pack returned one package");
    assert_eq!(
        packed_package
            .get("integrity")
            .and_then(serde_json::Value::as_str),
        Some(SEMVER_INTEGRITY),
        "npm tarball integrity differs from the published release"
    );
    let tarball = project.join("downloads").join(
        packed_package
            .get("filename")
            .and_then(serde_json::Value::as_str)
            .expect("npm pack filename"),
    );
    let semver_package = project.join("semver-provider");
    let installed = run(
        npm()
            .arg("install")
            .arg("--prefix")
            .arg(&semver_package)
            .args([
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
                "--no-bin-links",
            ])
            .arg(&tarball),
        "install the verified npm semver tarball",
    );
    assert!(
        installed.status.success(),
        "npm could not install verified semver tarball:\n{}",
        String::from_utf8_lossy(&installed.stderr)
    );
    let semver_root = semver_package.join("node_modules/semver");
    let semver_files = collect_package_files("node_modules/semver", &semver_root);
    let semver_manifest = format!(
        "package:\n    name: semverjs\n    version: 7.7.2\n    integration:\n        descriptor:\n            kind: foreign-runtime\n            runtime: node\n            version: 24.23.0\n            entrypoint: node_modules/semver/index.js\n            bindings: bindings.json\n        provenance:\n            record: provenance.json\n            origin: https://registry.npmjs.org/semver/7.7.2\n            key_id: {REGISTRY_KEY_ID}\n"
    );
    let mut semver_files = semver_files;
    semver_files.push((
        "bindings.json".to_string(),
        br#"{"version":1,"functions":[{"name":"compare","export":"compare","parameters":[{"name":"left","ty":"string"},{"name":"right","ty":"string"}],"returns":"i32"}]}"#.to_vec(),
    ));
    semver_files.push((
        "provenance.json".to_string(),
        format!(
            "{{\"registry\":\"https://registry.npmjs.org/semver/7.7.2\",\"integrity\":\"{SEMVER_INTEGRITY}\"}}\n"
        )
        .into_bytes(),
    ));
    add_signed_index_package_bytes(
        &index,
        &signing_key,
        "semverjs",
        "7.7.2",
        &semver_manifest,
        &semver_files,
    );

    let store = project.join("initial-store");
    for (name, tier, opt_in) in [
        ("cjsonupstream", "c-shim", false),
        ("nlohmannjson", "cxx-shim", false),
        ("upstreammath", "wasm-component", false),
        ("semverjs", "foreign-runtime", true),
    ] {
        let mut add = Command::new(env!("CARGO_BIN_EXE_noct"));
        add.args(["add", name, "--index"])
            .arg(&index)
            .args(["--tier", tier])
            .current_dir(project)
            .env("NOCT_KEYS", project.join("keys"))
            .env("NOCT_STORE", &store);
        if opt_in {
            add.arg("--opt-in");
        }
        let added = run(&mut add, &format!("add upstream package `{name}`"));
        assert!(
            added.status.success(),
            "could not add upstream package `{name}`:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&added.stdout),
            String::from_utf8_lossy(&added.stderr)
        );
    }

    let lock = std::fs::read_to_string(project.join("nestpkg.lock")).unwrap();
    assert!(
        lock.matches(&format!("signed_by: {REGISTRY_KEY_ID}"))
            .count()
            >= 4,
        "upstream provider lock entries omitted the signed-index publisher:\n{lock}"
    );
    for origin in [
        format!("https://github.com/microsoft/vcpkg/tree/{VCPKG_BASELINE}/ports/cjson"),
        format!(
            "https://github.com/microsoft/vcpkg/tree/{VCPKG_BASELINE}/ports/nlohmann-json"
        ),
        "https://github.com/bytecodealliance/wasmtime-rb/commit/8e6630334394736edf5e50e1fbb0529542ee6967".to_string(),
        "https://registry.npmjs.org/semver/7.7.2".to_string(),
    ] {
        assert!(
            lock.contains(&origin),
            "upstream provider lock omitted provenance origin `{origin}`:\n{lock}"
        );
    }
    let clean_store = project.join("clean-store");
    let get = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args(["get", "--index"])
            .arg(&index)
            .current_dir(project)
            .env("NOCT_KEYS", project.join("keys"))
            .env("NOCT_STORE", &clean_store),
        "fetch the real-upstream closure into a clean store",
    );
    assert!(
        get.status.success(),
        "could not fetch upstream providers into clean store:\n{}",
        String::from_utf8_lossy(&get.stderr)
    );
    let verified_store = snapshot_files(&clean_store);
    assert!(
        !verified_store.is_empty(),
        "clean fetch did not populate the dependency store"
    );

    std::fs::write(
        project.join("main.nv"),
        concat!(
            "extern \"C\" fn noct_cjson_answer_is_42() -> Int32\n\n",
            "fn main():\n",
            "    unsafe:\n",
            "        let cjson = noct_cjson_answer_is_42()\n",
            "        let json = noct_cxx_nlohmannjson_answer()\n",
            "        let sum = noct_wasm_upstreammath_add(40, 2)\n",
            "        print(\"{cjson},{json},{sum}\")\n",
            "    match noct_foreign_semverjs_compare(\"1.2.3\", \"1.2.4\"):\n",
            "        Ok(value):\n",
            "            if value == -1:\n",
            "                print(\"semver-ok\")\n",
            "            else:\n",
            "                print(\"semver-bad-result\")\n",
            "        Err(error):\n",
            "            print(\"semver-error:{error}\")\n",
        ),
    )
    .unwrap();

    let audit = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .arg("audit")
            .current_dir(project)
            .env("NOCT_STORE", &clean_store),
        "audit the upstream-provider lock",
    );
    assert!(
        audit.status.success(),
        "upstream-provider audit failed:\n{}",
        String::from_utf8_lossy(&audit.stderr)
    );
    let audit_output = String::from_utf8_lossy(&audit.stdout);
    for expected in [
        "cjsonupstream",
        "nlohmannjson",
        "upstreammath",
        "semverjs",
        "c-shim",
        "cxx-shim",
        "wasm-component",
        "foreign-runtime",
        REGISTRY_KEY_ID,
        "https://github.com/microsoft/vcpkg/",
        "https://github.com/bytecodealliance/wasmtime-rb/",
        "https://registry.npmjs.org/semver/7.7.2",
    ] {
        assert!(
            audit_output.contains(expected),
            "upstream audit omitted `{expected}`:\n{audit_output}"
        );
    }

    let docs = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args(["doc", "main.nv"])
            .current_dir(project)
            .env("NOCT_STORE", &clean_store),
        "document the upstream-provider application",
    );
    assert!(
        docs.status.success(),
        "upstream-provider documentation failed:\n{}",
        String::from_utf8_lossy(&docs.stderr)
    );
    let docs_output = String::from_utf8_lossy(&docs.stdout);
    for expected in [
        "cjsonupstream",
        "nlohmannjson",
        "upstreammath",
        "semverjs",
        "foreign-runtime (outside default trust)",
        "opt_in yes",
        "https://github.com/microsoft/vcpkg/",
        "https://github.com/bytecodealliance/wasmtime-rb/",
        "https://registry.npmjs.org/semver/7.7.2",
    ] {
        assert!(
            docs_output.contains(expected),
            "documentation omitted upstream provenance/trust metadata `{expected}`:\n{docs_output}"
        );
    }

    let node = std::env::var_os("NOCT_NODE").unwrap_or_else(|| "node".into());
    let executable = project.join(if cfg!(windows) { "app.exe" } else { "app" });
    let mut build = Command::new(env!("CARGO_BIN_EXE_noct"));
    build
        .args([
            "build",
            "main.nv",
            "--backend",
            "cranelift",
            "--frozen",
            "--offline",
            "-o",
        ])
        .arg(&executable)
        .current_dir(project)
        .env("NOCT_NODE", &node)
        .env("NOCT_STORE", &clean_store);
    if let Some(cxx) = std::env::var_os("CXX") {
        build.env("CXX", &cxx);
        if let Some(path) = compiler_path_with_toolchain_first(&cxx) {
            build.env("PATH", path);
        }
    }
    let build = run(
        &mut build,
        "build the upstream-provider application frozen/offline",
    );
    assert!(
        build.status.success(),
        "upstream-provider frozen/offline build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let mut execute = Command::new(&executable);
    execute.env("NOCT_NODE", &node);
    if let Some(cxx) = std::env::var_os("CXX") {
        if let Some(path) = compiler_path_with_toolchain_first(&cxx) {
            execute.env("PATH", path);
        }
    }
    let execution = run(&mut execute, "run the upstream-provider application");
    assert!(
        execution.status.success(),
        "upstream-provider executable failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&execution.stdout),
        String::from_utf8_lossy(&execution.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&execution.stdout).trim(),
        "1,42,42semver-ok",
        "the upstream APIs did not return the expected values"
    );
    assert_eq!(
        snapshot_files(&clean_store),
        verified_store,
        "frozen/offline upstream build modified the verified store"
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

    let node = std::env::var_os("NOCT_NODE").unwrap_or_else(|| "node".into());
    let node_version = run(
        Command::new(&node).arg("--version"),
        "query Node version for mixed-tier acceptance",
    );
    assert!(
        node_version.status.success(),
        "mixed-tier acceptance requires its configured Node runtime:\n{}",
        String::from_utf8_lossy(&node_version.stderr)
    );
    let node_version_text = String::from_utf8_lossy(&node_version.stdout);
    let node_version = node_version_text
        .trim()
        .strip_prefix('v')
        .unwrap_or(node_version_text.trim())
        .to_owned();
    assert!(
        std::env::var("NOCT_EXPECT_NODE_VERSION")
            .map(|expected| expected == node_version)
            .unwrap_or(true),
        "mixed-tier acceptance expected Node {}, found {node_version}",
        std::env::var("NOCT_EXPECT_NODE_VERSION").unwrap()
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
    let cxx_name = Path::new(&cxx)
        .file_stem()
        .and_then(std::ffi::OsStr::to_str)
        .unwrap_or_default();
    let cxx_version_arg = if cxx_name.eq_ignore_ascii_case("cl") {
        "/?"
    } else {
        "--version"
    };
    let cxx_check = run(
        &mut Command::new(&cxx).arg(cxx_version_arg),
        "check C++17 compiler",
    );
    assert!(
        cxx_check.status.success(),
        "mixed-tier acceptance requires its configured C++ compiler:\n{}",
        format!(
            "{}{}",
            String::from_utf8_lossy(&cxx_check.stdout),
            String::from_utf8_lossy(&cxx_check.stderr)
        )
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
        &format!("package:\n    name: jscheck\n    version: 1.0.0\n    integration:\n        descriptor:\n            kind: foreign-runtime\n            runtime: node\n            version: {node_version}\n            entrypoint: index.js\n            bindings: bindings.json\n"),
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

    let foreign_manifest = format!("package:\n    name: jscheck\n    version: 1.0.0\n    integration:\n        descriptor:\n            kind: foreign-runtime\n            runtime: node\n            version: {node_version}\n            entrypoint: index.js\n            bindings: bindings.json\n");
    let foreign_files = [
        (
            "index.js",
            std::fs::read_to_string(foreign.join("index.js")).unwrap(),
        ),
        (
            "bindings.json",
            std::fs::read_to_string(foreign.join("bindings.json")).unwrap(),
        ),
    ];
    let foreign_file_refs = foreign_files
        .iter()
        .map(|(path, contents)| (*path, contents.as_str()))
        .collect::<Vec<_>>();
    let index = signed_index(
        project,
        "jscheck",
        "1.0.0",
        &foreign_manifest,
        &foreign_file_refs,
    );
    let signing_key = SigningKey::from_bytes(&REGISTRY_SEED);
    add_signed_index_package(
        &index,
        &signing_key,
        "parent",
        "1.0.0",
        "package:\n    name: parent\n    version: 1.0.0\ndependencies:\n    jscheck:\n        version: =1.0.0\n        tier: foreign-runtime\n        opt_in: true\n",
        &[("lib.nv", "fn parent():\n    pass\n")],
    );

    let dependencies = [
        ("base", "deps/base", "native", false),
        ("cverify", "deps/cverify", "c-shim", false),
        ("cppcheck", "deps/cppcheck", "cxx-shim", false),
        ("math", "deps/math", "wasm-component", false),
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

    let manifest_before_transitive_add = std::fs::read(project.join("nestpkg.nvpm")).unwrap();
    let lock_before_transitive_add = std::fs::read(project.join("nestpkg.lock")).unwrap();
    let transitive_foreign = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args([
                "add",
                "parent",
                "--index",
                index.to_str().unwrap(),
                "--tier",
                "native",
            ])
            .current_dir(project)
            .env("NOCT_KEYS", project.join("keys"))
            .env("NOCT_STORE", &store),
        "reject a transitive foreign-runtime dependency in the mixed-tier flow",
    );
    let transitive_stderr = String::from_utf8_lossy(&transitive_foreign.stderr);
    assert!(
        !transitive_foreign.status.success()
            && transitive_stderr.contains("foreign-runtime")
            && transitive_stderr.contains("parent"),
        "mixed-tier registry accepted a transitive foreign-runtime dependency:\n{transitive_stderr}"
    );
    assert_eq!(
        std::fs::read(project.join("nestpkg.nvpm")).unwrap(),
        manifest_before_transitive_add,
        "transitive foreign-runtime rejection changed the project manifest"
    );
    assert_eq!(
        std::fs::read(project.join("nestpkg.lock")).unwrap(),
        lock_before_transitive_add,
        "transitive foreign-runtime rejection changed the lockfile"
    );

    let registry_package = index.join("jscheck/1.0.0");
    let original_signature = std::fs::read(registry_package.join("pkg.sig")).unwrap();
    let original_archive = std::fs::read(registry_package.join("pkg.bin")).unwrap();
    std::fs::write(
        registry_package.join("pkg.sig"),
        format!("{}\n", "00".repeat(64)),
    )
    .unwrap();
    let bad_signature = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args([
                "add",
                "jscheck",
                "--index",
                index.to_str().unwrap(),
                "--tier",
                "foreign-runtime",
                "--opt-in",
            ])
            .current_dir(project)
            .env("NOCT_KEYS", project.join("keys"))
            .env("NOCT_STORE", &store),
        "reject a tampered signed mixed-tier package",
    );
    assert!(
        !bad_signature.status.success()
            && String::from_utf8_lossy(&bad_signature.stderr).contains("signature mismatch"),
        "mixed-tier registry accepted a tampered package signature:\n{}",
        String::from_utf8_lossy(&bad_signature.stderr)
    );
    assert!(
        !store.exists() || snapshot_files(&store).is_empty(),
        "rejected registry signature wrote package content to the store"
    );
    std::fs::write(registry_package.join("pkg.sig"), &original_signature).unwrap();
    let mut tampered_archive = original_archive.clone();
    tampered_archive[0] ^= 0xff;
    std::fs::write(registry_package.join("pkg.bin"), tampered_archive).unwrap();
    let bad_digest = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args([
                "add",
                "jscheck",
                "--index",
                index.to_str().unwrap(),
                "--tier",
                "foreign-runtime",
                "--opt-in",
            ])
            .current_dir(project)
            .env("NOCT_KEYS", project.join("keys"))
            .env("NOCT_STORE", &store),
        "reject a mixed-tier package with a bad digest",
    );
    assert!(
        !bad_digest.status.success()
            && String::from_utf8_lossy(&bad_digest.stderr).contains("hash mismatch"),
        "mixed-tier registry accepted package bytes with a bad digest:\n{}",
        String::from_utf8_lossy(&bad_digest.stderr)
    );
    assert!(
        !store.exists() || snapshot_files(&store).is_empty(),
        "rejected registry digest wrote package content to the store"
    );
    std::fs::write(registry_package.join("pkg.bin"), &original_archive).unwrap();
    let add_foreign = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args([
                "add",
                "jscheck",
                "--index",
                index.to_str().unwrap(),
                "--tier",
                "foreign-runtime",
                "--opt-in",
            ])
            .current_dir(project)
            .env("NOCT_KEYS", project.join("keys"))
            .env("NOCT_STORE", &store),
        "add the signed foreign-runtime mixed-tier dependency",
    );
    assert!(
        add_foreign.status.success(),
        "could not add signed mixed-tier dependency:\n{}",
        String::from_utf8_lossy(&add_foreign.stderr)
    );
    assert!(
        std::fs::read_to_string(project.join("nestpkg.lock"))
            .unwrap()
            .contains(&format!("signed_by: {REGISTRY_KEY_ID}")),
        "mixed-tier lock omitted the registry signer"
    );
    let clean_store = project.join("clean-store");
    let get_foreign = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args(["get", "--index", index.to_str().unwrap()])
            .current_dir(project)
            .env("NOCT_KEYS", project.join("keys"))
            .env("NOCT_STORE", &clean_store),
        "fetch the signed mixed-tier closure from a clean store",
    );
    assert!(
        get_foreign.status.success(),
        "could not restore the clean mixed-tier store:\n{}",
        String::from_utf8_lossy(&get_foreign.stderr)
    );
    let verified_store_snapshot = snapshot_files(&clean_store);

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
        .env("NOCT_STORE", &clean_store)
        .env("CXX", &cxx);
    if let Some(path) = &cxx_path {
        build_command.env("PATH", path);
    }
    if cfg!(target_os = "linux")
        && std::env::var("NOCT_CXX_SHIM_ASAN")
            .map(|value| value == "1")
            .unwrap_or(false)
    {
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

    let incompatible_target = if host.contains("windows") {
        "x86_64-unknown-linux-gnu"
    } else {
        "x86_64-pc-windows-msvc"
    };
    set_dependency_artifact_target(project, "cverify", incompatible_target);
    let target_mismatch = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args(["build", "main.nv", "--frozen", "--offline"])
            .current_dir(project)
            .env("NOCT_STORE", &clean_store),
        "reject a mixed-tier target artifact mismatch",
    );
    assert!(
        !target_mismatch.status.success()
            && String::from_utf8_lossy(&target_mismatch.stderr)
                .contains("has no integration artifact"),
        "mixed-tier build accepted an artifact for another target:\n{}",
        String::from_utf8_lossy(&target_mismatch.stderr)
    );
    set_dependency_artifact_target(project, "cverify", "any");

    let cpp_bindings = cxx_shim.join("bindings.json");
    let valid_cpp_bindings = std::fs::read_to_string(&cpp_bindings).unwrap();
    std::fs::write(
        &cpp_bindings,
        valid_cpp_bindings.replace(
            "\"headers\":[\"include/check.hpp\"]",
            "\"headers\":[\"include/missing.hpp\"]",
        ),
    )
    .unwrap();
    let cpp_header_mismatch = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args(["build", "main.nv", "--frozen", "--offline"])
            .current_dir(project)
            .env("NOCT_STORE", &clean_store),
        "reject mismatched C++ binding headers",
    );
    assert!(
        !cpp_header_mismatch.status.success()
            && String::from_utf8_lossy(&cpp_header_mismatch.stderr)
                .contains("must list exactly the headers"),
        "mixed-tier build accepted binding/header disagreement:\n{}",
        String::from_utf8_lossy(&cpp_header_mismatch.stderr)
    );
    std::fs::write(&cpp_bindings, valid_cpp_bindings).unwrap();

    let wit_path = component_package.join("wit/world.wit");
    let valid_wit = std::fs::read_to_string(&wit_path).unwrap();
    std::fs::write(
        &wit_path,
        "package test:math@1.0.0;\nworld math {\n    import clock: func();\n    export add: func(left: u32, right: u32) -> u32;\n}\n",
    )
    .unwrap();
    let wit_import = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args(["build", "main.nv", "--frozen", "--offline"])
            .current_dir(project)
            .env("NOCT_STORE", &clean_store),
        "reject unsupported WIT imports",
    );
    assert!(
        !wit_import.status.success()
            && String::from_utf8_lossy(&wit_import.stderr)
                .contains("imports host items; WASM package imports are not supported"),
        "mixed-tier build accepted unsupported WIT imports:\n{}",
        String::from_utf8_lossy(&wit_import.stderr)
    );
    std::fs::write(&wit_path, valid_wit).unwrap();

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
                && output.contains(&format!("foreign-runtime requires Node v{node_version}")),
            "wrong Node version was not surfaced by the foreign binding:\n{output}"
        );
    }

    let audit = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .arg("audit")
            .current_dir(project)
            .env("NOCT_STORE", &clean_store),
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
            .env("NOCT_STORE", &clean_store),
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
    assert_eq!(
        snapshot_files(&clean_store),
        verified_store_snapshot,
        "frozen/offline build changed the previously verified dependency store"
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
            .env("NOCT_STORE", &clean_store),
        "reject mixed-tier lock drift",
    );
    assert!(
        !drift.status.success() && String::from_utf8_lossy(&drift.stderr).contains("lock"),
        "frozen mixed-tier build accepted manifest/lock drift:\n{}",
        String::from_utf8_lossy(&drift.stderr)
    );

    std::fs::write(&manifest_path, original_manifest).unwrap();
    let bad_bindings_project = project.join("bad-bindings-project");
    let bad_bindings_provider = bad_bindings_project.join("deps/jsbad");
    std::fs::create_dir_all(&bad_bindings_provider).unwrap();
    std::fs::write(
        bad_bindings_project.join("nestpkg.nvpm"),
        "package:\n    name: bad_bindings_app\n    version: 1.0.0\ndependencies:\n    jsbad:\n        version: =1.0.0\n        tier: foreign-runtime\n        opt_in: true\n        path: deps/jsbad\n",
    )
    .unwrap();
    std::fs::write(
        bad_bindings_project.join("main.nv"),
        "fn main():\n    pass\n",
    )
    .unwrap();
    std::fs::write(
        bad_bindings_provider.join("nestpkg.nvpm"),
        &format!("package:\n    name: jsbad\n    version: 1.0.0\n    integration:\n        descriptor:\n            kind: foreign-runtime\n            runtime: node\n            version: {node_version}\n            entrypoint: index.js\n            bindings: bindings.json\n"),
    )
    .unwrap();
    std::fs::write(
        bad_bindings_provider.join("index.js"),
        "module.exports = {};\n",
    )
    .unwrap();
    std::fs::write(
        bad_bindings_provider.join("bindings.json"),
        r#"{"version":2,"functions":[]}"#,
    )
    .unwrap();
    let invalid_bindings = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args(["build", "main.nv"])
            .current_dir(&bad_bindings_project)
            .env("NOCT_STORE", &clean_store),
        "reject a malformed mixed-tier provider binding",
    );
    assert!(
        !invalid_bindings.status.success()
            && String::from_utf8_lossy(&invalid_bindings.stderr)
                .contains("unsupported foreign-runtime bindings version 2"),
        "mixed-tier build accepted an unsupported binding schema:\n{}",
        String::from_utf8_lossy(&invalid_bindings.stderr)
    );

    let store_point = std::fs::read_to_string(clean_store.join("points/jscheck-1.0.0.point"))
        .expect("read signed foreign-runtime store point");
    let stored_foreign = clean_store.join(store_point.trim());
    let stored_entrypoint = stored_foreign.join("index.js");
    let mut permissions = std::fs::metadata(&stored_entrypoint)
        .expect("stat stored foreign-runtime entrypoint")
        .permissions();
    permissions.set_readonly(false);
    std::fs::set_permissions(&stored_entrypoint, permissions)
        .expect("make stored entrypoint writable for tamper test");
    std::fs::write(&stored_entrypoint, "module.exports = {};\n")
        .expect("tamper with verified foreign-runtime tree");
    let tampered_tree = run(
        Command::new(env!("CARGO_BIN_EXE_noct"))
            .args(["build", "main.nv", "--frozen", "--offline"])
            .current_dir(project)
            .env("NOCT_KEYS", project.join("keys"))
            .env("NOCT_STORE", &clean_store),
        "reject tampered signed mixed-tier store content",
    );
    assert!(
        !tampered_tree.status.success()
            && String::from_utf8_lossy(&tampered_tree.stderr).contains("tree hash mismatch"),
        "mixed-tier build accepted tampered stored registry content:\n{}",
        String::from_utf8_lossy(&tampered_tree.stderr)
    );
    let mut cleanup_permissions = std::fs::metadata(&stored_entrypoint)
        .expect("stat tampered entrypoint for fixture cleanup")
        .permissions();
    cleanup_permissions.set_readonly(false);
    std::fs::set_permissions(&stored_entrypoint, cleanup_permissions)
        .expect("make tampered entrypoint removable");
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
    let asan = cfg!(target_os = "linux")
        && std::env::var("NOCT_CXX_SHIM_ASAN")
            .map(|value| value == "1")
            .unwrap_or(false);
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
    if asan {
        build_command.env("NOCT_CXX_SHIM_ASAN", "1");
    }
    let build = run(&mut build_command, "build the packaged C++ shim");
    assert!(
        build.status.success(),
        "package build failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let mut execution_command = Command::new(&executable);
    if asan {
        // Rust's final link can place libasan after other shared dependencies.
        execution_command.env("LD_PRELOAD", "libasan.so.8");
    }
    let execution = run(&mut execution_command, "run the packaged C++ shim");
    assert!(
        execution.status.success(),
        "C++ shim executable failed: {:?}\nstdout:\n{}\nstderr:\n{}",
        execution.status,
        String::from_utf8_lossy(&execution.stdout),
        String::from_utf8_lossy(&execution.stderr)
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
