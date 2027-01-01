//! `noct build` — compile a .nv program to a native binary (Phase 3).
//!
//! Usage:
//!   noct build [file.nv] [-o <out.exe>] [--release] [--frozen]
//!   noct build [file.nv] --emit-nir[=<path>]
//!   noct build [file.nv] --emit-wasm[=<path>]
//!
//! ## `--emit-nir`: the IR dump leaf
//!
//! `noct build --emit-nir` writes the canonical `.nvir` text dump
//! (NIR.md §7.1) and stops. Emission happens right after lowering, so
//! inspecting IR never pays for — or depends on — a native toolchain:
//! no staging dir, no codegen, no cargo. The bare flag writes into
//! `.noct/artifacts/<profile>/target-independent/nir/ir/<package>/`;
//! `=<path>` writes exactly there. There is deliberately no stdout form: a dump that scrolls past
//! is not diffable, and being able to `git diff` a dump is the point.
//! A program that does not compile writes nothing (NIR.md §7.1 — a
//! partial dump that looks plausible is worse than no file).
//!
//! ## Strategy: cargo piggyback (NOT raw link.exe)
//!
//! Linking a backend-emitted native object against `runtime-native` (a Rust
//! crate using std) with raw `link.exe` would require re-resolving the
//! Rust std staticlibs, the MSVC/SDK lib paths, and the CRT entry — all of
//! which cargo already knows. So `noct build` generates a tiny shim crate
//! in a temp dir and lets `cargo build` do the final link:
//!
//! ```text
//! <staging>/module.obj   <- backend artifact emitted by this process
//! <staging>/Cargo.toml   <- bin crate + `runtime-native` path dependency
//! <staging>/src/main.rs  <- extern `noctivue_main`; propagate exit code
//! <staging>/build.rs     <- cargo:rustc-link-arg=<staging>/module.obj
//! ```
//!
//! The shim's `main` calls the exported `noctivue_main` (the driver's
//! entry convention: `() -> i64`) and propagates a validated 0–255 exit
//! code. `runtime-native` arrives as a normal rlib
//! path dependency, so its symbols resolve like any Rust dependency.
//!
//! Consequences, stated plainly:
//! - `cargo` must be on PATH (or `CARGO` set) — a toolchain requirement,
//!   reported loudly, not a silent fallback to anything else.
//! - `runtime-native`'s source must sit next to this crate's source at
//!   `../runtime-native` (compile-time `CARGO_MANIFEST_DIR`-relative). True
//!   for every checkout build; registry installs are a post-M5 problem.
//! - First build compiles `runtime-native` (~tens of seconds); later builds
//!   reuse the shared target cache below and take seconds.
//! - The staging dir is deleted on success but KEPT on failure, with its
//!   path printed, so a broken link is debuggable instead of vanishing.

use compiler::backends::{
    self, ArtifactFormat, BackendKind, BackendOptions, CompilationIntent, OptimizationLevel,
    TargetSpec,
};
use compiler::diagnostics::{Diagnostic, DiagnosticSink};
use compiler::{lexer, parser, resolver, typeck};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);
const ANDROID_TARGET: &str = "aarch64-linux-android";
const WEB_TARGET: &str = "wasm32-unknown-unknown";

fn report_codegen_error(
    context: &str,
    error: compiler::backends::BackendError,
    files: &[(String, usize)],
    source: &str,
) {
    let message = format!("{} backend: {}", error.backend, error.message);
    if let Some(span) = error.span {
        let mut sink = DiagnosticSink::new();
        sink.emit(Diagnostic::error(message).with_span(span, "code generation failed"));
        crate::cmd_run::print_diagnostics_multi(files, source, &sink);
    } else {
        eprintln!("noct build: {context}: {message}");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform {
    Android,
    Linux,
    Windows,
    Macos,
    Web,
}

fn parse_platform_flag(flag: &str) -> Option<Platform> {
    match flag {
        "--android" => Some(Platform::Android),
        "--linux" => Some(Platform::Linux),
        "--windows" => Some(Platform::Windows),
        "--macos" => Some(Platform::Macos),
        "--web" => Some(Platform::Web),
        _ => None,
    }
}

fn platform_target(platform: Platform) -> Option<&'static str> {
    match platform {
        Platform::Android => Some(ANDROID_TARGET),
        Platform::Web => Some(WEB_TARGET),
        Platform::Linux => {
            #[cfg(target_arch = "x86_64")]
            return Some("x86_64-unknown-linux-gnu");
            #[cfg(target_arch = "aarch64")]
            return Some("aarch64-unknown-linux-gnu");
            #[cfg(target_arch = "x86")]
            return Some("i686-unknown-linux-gnu");
            #[allow(unreachable_code)]
            None
        }
        Platform::Windows => {
            #[cfg(target_arch = "x86_64")]
            return Some("x86_64-pc-windows-msvc");
            #[cfg(target_arch = "aarch64")]
            return Some("aarch64-pc-windows-msvc");
            #[cfg(target_arch = "x86")]
            return Some("i686-pc-windows-msvc");
            #[allow(unreachable_code)]
            None
        }
        Platform::Macos => {
            #[cfg(target_arch = "x86_64")]
            return Some("x86_64-apple-darwin");
            #[cfg(target_arch = "aarch64")]
            return Some("aarch64-apple-darwin");
            #[allow(unreachable_code)]
            None
        }
    }
}

fn platform_matches_host(platform: Platform) -> bool {
    match platform {
        Platform::Android | Platform::Web => false,
        Platform::Linux => cfg!(target_os = "linux"),
        Platform::Windows => cfg!(target_os = "windows"),
        Platform::Macos => cfg!(target_os = "macos"),
    }
}

/// Cargo target cache shared across ALL `noct build` invocations on this
/// machine: `<temp>/noctivue-target-cache`, unless `NOCT_BUILD_CACHE`
/// selects another cache root. Cargo locks compilation of shared
/// dependencies; each build uses a unique shim target so the final
/// executable cannot race another invocation's copy.
pub(crate) fn shared_target_dir() -> PathBuf {
    std::env::var_os("NOCT_BUILD_CACHE")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("noctivue-target-cache"))
}

/// Directory holding the `runtime-native` crate source used to link native
/// builds.
///
/// Resolution order:
///   1. `NOCT_RUNTIME_NATIVE` - explicit override.
///   2. `<exe_dir>/../lib/noctivue/runtime-native` - the installed SDK layout.
///   3. `CARGO_MANIFEST_DIR/../runtime-native` - a source checkout (baked at
///      compile time; the only option during development).
///
/// The old implementation only had (3), so a copied SDK still linked against
/// the build machine's checkout.
fn resolve_runtime_native(
    override_dir: Option<PathBuf>,
    exe_dir: Option<&Path>,
    dev_dir: PathBuf,
) -> PathBuf {
    if let Some(dir) = override_dir {
        return dir;
    }
    if let Some(exe_dir) = exe_dir {
        let candidate = exe_dir
            .join("..")
            .join("lib")
            .join("noctivue")
            .join("runtime-native");
        if candidate.is_dir() {
            return candidate;
        }
    }
    dev_dir
}

fn runtime_native_dir() -> PathBuf {
    let override_dir = std::env::var_os("NOCT_RUNTIME_NATIVE")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf));
    let dev_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("runtime-native");
    resolve_runtime_native(override_dir, exe_dir.as_deref(), dev_dir)
}

fn usage() {
    eprintln!(
        "usage: noct build [file.nv...] [-o <output>] [--runtime=rust|noctivue] [--android|--linux|--windows|--macos|--web] [--ui-engine <legacy|new>] [--target <triple>] [--backend <auto|cranelift|llvm|wasm>] [--intent <name>] [--release] [--frozen] [--offline] [--index <dir>] [--skia-gl] [--emit-nir[=<path>]] [--emit-object[=<path>]] [--freestanding] [--emit-wasm[=<path>]]"
    );
    eprintln!("  multiple files concatenate in order, entry point last (tank libraries first)");
    eprintln!("  --frozen: require a current lock and verified store contents; never fetch");
    eprintln!("  --offline: never fetch; a dependency missing from the store is an error");
    eprintln!("  --index <dir>: fetch a locked dependency missing from the store while building");
    eprintln!(
        "  assets/: copied beside native executables and resolved as the bundled-resource root"
    );
    eprintln!(
        "  --backend <name>: select codegen (default: auto; explicit backends never fall back)"
    );
    eprintln!("  --intent <name>: development, short-lived, performance, compute, production, low-latency, benchmark-selected, profile-guided, or jit");
    eprintln!("  --explain-backend: print the planner's backend choice and reason");
    eprintln!("  --emit-nir[=<path>]: write the NIR text dump (.nvir) and stop (no codegen/link)");
    eprintln!("  --emit-object[=<path>]: write a native object and stop (no runtime link)");
    eprintln!("  --freestanding: bare-metal object only (requires x86_64-unknown-none)");
    eprintln!(
        "  --runtime=noctivue: experimental Windows x64 runtime; build runtime-native-nv first"
    );
    eprintln!("  --android: build an Android package (default arm64; use --target for an explicit triple)");
    eprintln!("  --linux, --windows, --macos: build for the host platform, or select object target with --emit-object");
    eprintln!("  --web: emit a WebAssembly module (alias for --emit-wasm)");
    eprintln!(
        "  --ui-engine <legacy|new>: select the UI engine (default: legacy; new is not yet available)"
    );
    eprintln!("  --target <triple>: select an explicit object/WASM/Android target triple");
    eprintln!(
        "  --android-format <apk|aab>: select Android package format (AAB needs BUNDLETOOL_JAR)"
    );
    eprintln!("  --skia-gl: enable the Skia OpenGL renderer for supported native GUI builds");
    eprintln!("  --emit-wasm[=<path>]: emit a WebAssembly module (selects the WASM backend)");
}

fn default_artifact_path(
    files: &[(String, usize)],
    release: bool,
    target: &str,
    backend: &str,
    product: &str,
    extension: &str,
) -> Result<PathBuf, String> {
    let last = files
        .last()
        .map(|(path, _)| path.as_str())
        .unwrap_or("module.nv");
    let path = Path::new(last);
    let stem = path
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "module".to_string());
    let package = manifest_package()
        .map(|(name, _)| name)
        .unwrap_or_else(|| stem.clone());
    let filename = if extension.is_empty() {
        stem
    } else {
        format!("{stem}.{extension}")
    };
    let profile = if release { "release" } else { "debug" };
    crate::artifacts::output_path(
        Path::new("."),
        profile,
        target,
        backend,
        product,
        &package,
        &filename,
    )
}

fn create_artifact_parent(path: &Path) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    std::fs::create_dir_all(parent).map_err(|error| {
        format!(
            "cannot create artifact directory {}: {error}",
            parent.display()
        )
    })
}

fn copy_bundled_assets(project_root: &Path, out_path: &Path) -> Result<Option<PathBuf>, String> {
    let source = project_root.join("assets");
    let source_metadata = match std::fs::symlink_metadata(&source) {
        Ok(metadata) => Some(metadata),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(format!(
                "cannot inspect bundled assets directory {}: {error}",
                source.display()
            ))
        }
    };
    let source = match source_metadata {
        Some(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(format!(
                    "bundled assets path {} must be a real directory",
                    source.display()
                ));
            }
            Some(source.canonicalize().map_err(|error| {
                format!(
                    "cannot resolve bundled assets directory {}: {error}",
                    source.display()
                )
            })?)
        }
        None => None,
    };
    let output_parent = out_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let destination = output_parent.join("assets");
    let parent = output_parent.canonicalize().map_err(|error| {
        format!(
            "cannot resolve executable output directory {}: {error}",
            output_parent.display()
        )
    })?;
    let destination_identity = parent.join("assets");
    let destination_metadata = match std::fs::symlink_metadata(&destination) {
        Ok(metadata) => {
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err(format!(
                    "bundled asset destination {} must be a real directory",
                    destination.display()
                ));
            }
            Some(metadata)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(format!(
                "cannot inspect bundled asset destination {}: {error}",
                destination.display()
            ));
        }
    };
    if let Some(source_root) = source.as_deref() {
        if destination_metadata.is_some() {
            let destination_root = destination.canonicalize().map_err(|error| {
                format!(
                    "cannot resolve bundled asset destination {}: {error}",
                    destination.display()
                )
            })?;
            if destination_root == source_root {
                crate::app_assets::generate_icon_assets(project_root, &destination)?;
                return Ok(Some(destination));
            }
            if destination_root.starts_with(source_root)
                || source_root.starts_with(&destination_root)
            {
                return Err(
                    "bundled asset source and destination directories must not overlap".into(),
                );
            }
        } else if destination_identity.starts_with(source_root)
            || source_root.starts_with(&destination_identity)
        {
            return Err("bundled asset source and destination directories must not overlap".into());
        }
    }

    match source {
        Some(source) => copy_asset_directory(&source, &destination)?,
        None => {
            if destination_metadata.is_none() {
                std::fs::create_dir(&destination).map_err(|error| {
                    format!(
                        "cannot create bundled assets directory {}: {error}",
                        destination.display()
                    )
                })?;
            }
        }
    }
    crate::app_assets::generate_icon_assets(project_root, &destination)?;
    Ok(Some(destination))
}

fn copy_asset_directory(source: &Path, destination: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(destination) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
            return Err(format!(
                "bundled asset destination {} must be a real directory",
                destination.display()
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir(destination).map_err(|error| {
                format!(
                    "cannot create bundled asset destination {}: {error}",
                    destination.display()
                )
            })?;
        }
        Err(error) => {
            return Err(format!(
                "cannot inspect bundled asset destination {}: {error}",
                destination.display()
            ));
        }
    }
    let entries = std::fs::read_dir(source).map_err(|error| {
        format!(
            "cannot read bundled assets directory {}: {error}",
            source.display()
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| {
            format!(
                "cannot read an entry in bundled assets directory {}: {error}",
                source.display()
            )
        })?;
        let source_path = entry.path();
        let destination_path = destination.join(entry.file_name());
        let file_type = entry.file_type().map_err(|error| {
            format!(
                "cannot inspect bundled asset {}: {error}",
                source_path.display()
            )
        })?;
        if file_type.is_symlink() {
            return Err(format!(
                "bundled asset {} must not be a symbolic link",
                source_path.display()
            ));
        }
        if file_type.is_dir() {
            copy_asset_directory(&source_path, &destination_path)?;
        } else if file_type.is_file() {
            match std::fs::symlink_metadata(&destination_path) {
                Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
                    return Err(format!(
                        "bundled asset destination {} must be a regular file",
                        destination_path.display()
                    ));
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!(
                        "cannot inspect bundled asset destination {}: {error}",
                        destination_path.display()
                    ));
                }
            }
            std::fs::copy(&source_path, &destination_path).map_err(|error| {
                format!(
                    "cannot copy bundled asset {} to {}: {error}",
                    source_path.display(),
                    destination_path.display()
                )
            })?;
        } else {
            return Err(format!(
                "bundled asset {} is not a regular file or directory",
                source_path.display()
            ));
        }
    }
    Ok(())
}

fn object_extension(target: Option<&str>) -> &'static str {
    let windows_target = target
        .map(|triple| triple.contains("windows"))
        .unwrap_or(cfg!(windows));
    if windows_target {
        "obj"
    } else {
        "o"
    }
}

/// `(name, version)` from the manifest, for the dump header. A missing or
/// invalid manifest yields `None` (rendered as `-`): a dump is a debugging
/// artifact, so a broken manifest must not block emitting one — the build
/// gates that already run before this point.
fn manifest_package() -> Option<(String, String)> {
    let text = std::fs::read_to_string("nestpkg.nvpm").ok()?;
    let manifest = crate::workspace::parse_member_manifest(Path::new("."), &text).ok()?;
    Some((manifest.package.name, manifest.package.version.to_string()))
}

pub(crate) fn validate_package_args(args: &[String]) -> Result<(), String> {
    let mut gate = crate::registry::Gate::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--frozen" | "--locked" => gate.frozen = true,
            "--offline" => gate.offline = true,
            "--index" => {
                let value = args
                    .next()
                    .ok_or_else(|| "--index needs a directory".to_string())?;
                gate.index = Some(PathBuf::from(value));
            }
            "-o" | "--out" | "--target" | "--backend" | "--intent" | "--android-format" => {
                args.next();
            }
            _ => {}
        }
    }
    validate_package_gate(gate)
}

fn validate_package_gate(gate: crate::registry::Gate) -> Result<(), String> {
    if gate.frozen && gate.index.is_some() {
        return Err("--frozen cannot be combined with --index because fetching is disabled".into());
    }
    crate::registry::require_package_current(Path::new("."), &gate)
}

pub fn run(args: &[String]) -> i32 {
    let mut inputs: Vec<&str> = Vec::new();
    let mut out: Option<&str> = None;
    let mut release = false;
    let mut frozen = false;
    let mut offline = false;
    let mut index: Option<PathBuf> = None;
    let mut backend = BackendKind::Auto;
    let mut intent = None;
    let mut explain_backend = false;
    // `Some(None)` = bare `--emit-nir`; `Some(Some(path))` = explicit path.
    let mut emit_nir: Option<Option<String>> = None;
    let mut emit_object: Option<Option<String>> = None;
    let mut noctivue_runtime = false;
    let mut emit_wasm: Option<Option<String>> = None;
    let mut freestanding = false;
    let mut target: Option<String> = None;
    let mut selected_platform = None;
    let mut android_format: Option<String> = None;
    let mut skia_gl = false;
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-o" | "--out" => match it.next() {
                Some(v) => out = Some(v.as_str()),
                None => {
                    eprintln!("noct build: {a} needs a value");
                    usage();
                    return 1;
                }
            },
            "--index" => match it.next() {
                Some(v) => index = Some(PathBuf::from(v)),
                None => {
                    eprintln!("noct build: --index needs a directory");
                    usage();
                    return 1;
                }
            },
            "--target" => match it.next() {
                Some(value) => target = Some(value.clone()),
                None => {
                    eprintln!("noct build: --target needs a triple");
                    usage();
                    return 1;
                }
            },
            flag if parse_platform_flag(flag).is_some() => {
                if selected_platform.is_some() {
                    eprintln!("noct build: select only one platform flag");
                    usage();
                    return 1;
                }
                selected_platform = parse_platform_flag(flag);
            }
            "--android-format" => match it.next().map(|value| value.as_str()) {
                Some("apk") => android_format = Some("apk".to_string()),
                Some("aab") => android_format = Some("aab".to_string()),
                Some(value) => {
                    eprintln!("noct build: unsupported Android format `{value}`");
                    usage();
                    return 1;
                }
                None => {
                    eprintln!("noct build: --android-format needs `apk` or `aab`");
                    usage();
                    return 1;
                }
            },
            "--backend" => match it.next().map(|value| value.as_str()) {
                Some("auto") => backend = BackendKind::Auto,
                Some("cranelift") => backend = BackendKind::Cranelift,
                Some("llvm") => backend = BackendKind::Llvm,
                Some("wasm") => backend = BackendKind::Wasm,
                Some(value) => {
                    eprintln!("noct build: unsupported backend `{value}`");
                    usage();
                    return 1;
                }
                None => {
                    eprintln!("noct build: --backend needs a value");
                    usage();
                    return 1;
                }
            },
            "--intent" => {
                intent = match it.next().map(|value| value.as_str()) {
                    Some("development") => Some(CompilationIntent::Development),
                    Some("short-lived") => Some(CompilationIntent::ShortLived),
                    Some("performance") => Some(CompilationIntent::PerformanceCritical),
                    Some("compute") => Some(CompilationIntent::ComputeIntensive),
                    Some("production") => Some(CompilationIntent::Production),
                    Some("low-latency") => Some(CompilationIntent::LowLatency),
                    Some("benchmark-selected") => Some(CompilationIntent::BenchmarkSelected),
                    Some("profile-guided") => Some(CompilationIntent::ProfileGuided),
                    Some("jit") => Some(CompilationIntent::Jit),
                    Some(value) => {
                        eprintln!("noct build: unsupported compilation intent `{value}`");
                        usage();
                        return 1;
                    }
                    None => {
                        eprintln!("noct build: --intent needs a value");
                        usage();
                        return 1;
                    }
                };
            }
            "--explain-backend" => explain_backend = true,
            "--release" => release = true,
            "--freestanding" => freestanding = true,
            "--skia-gl" => skia_gl = true,
            // Auto-fetch on a store miss is opt-OUT, not opt-in: the
            // lock still decides WHAT is fetched, and `--frozen` /
            // `--offline` take it away again.
            "--offline" => offline = true,
            // `--emit-nir` writes the canonical text dump (NIR.md §7.1) and
            // stops: no staging, no codegen, no link. Bare = derive the name
            // from the entry file's stem; `=path` writes exactly there.
            // `--emit-nir=-` is deliberately NOT stdout: a dump that scrolls
            // past is not diffable, and the whole point is a file you can
            // `git diff`.
            "--emit-nir" => emit_nir = Some(None),
            other if other.starts_with("--emit-nir=") => {
                emit_nir = Some(Some(other["--emit-nir=".len()..].to_string()))
            }
            "--emit-object" => emit_object = Some(None),
            "--runtime=rust" => noctivue_runtime = false,
            "--runtime=noctivue" => noctivue_runtime = true,
            other if other.starts_with("--emit-object=") => {
                emit_object = Some(Some(other["--emit-object=".len()..].to_string()))
            }
            "--emit-wasm" => emit_wasm = Some(None),
            other if other.starts_with("--emit-wasm=") => {
                emit_wasm = Some(Some(other["--emit-wasm=".len()..].to_string()))
            }
            // Canonical reproducible-builds flag. `--locked` is a hidden
            // alias (trivial in this hand-rolled parser; intentionally
            // absent from usage()).
            "--frozen" | "--locked" => frozen = true,
            "-h" | "--help" => {
                usage();
                return 0;
            }
            other if other.starts_with('-') => {
                eprintln!("noct build: unknown flag `{other}`");
                usage();
                return 1;
            }
            other => {
                inputs.push(other);
            }
        }
    }
    if let Some(platform) = selected_platform {
        if target.is_some() {
            eprintln!("noct build: platform flags cannot be combined with --target");
            return 1;
        }
        match platform {
            Platform::Android => target = Some(ANDROID_TARGET.to_string()),
            Platform::Web => {
                if emit_object.is_some() {
                    eprintln!("noct build: --web cannot be combined with --emit-object");
                    return 1;
                }
                emit_wasm.get_or_insert(None);
            }
            Platform::Linux | Platform::Windows | Platform::Macos => {
                if emit_wasm.is_some() {
                    eprintln!(
                        "noct build: native platform flags cannot be combined with --emit-wasm"
                    );
                    return 1;
                }
                if emit_object.is_some() {
                    let Some(triple) = platform_target(platform) else {
                        eprintln!("noct build: this host architecture has no default target for that platform");
                        return 1;
                    };
                    target = Some(triple.to_string());
                } else if !platform_matches_host(platform)
                    && !(noctivue_runtime && matches!(platform, Platform::Windows))
                {
                    let flag = match platform {
                        Platform::Linux => "--linux",
                        Platform::Windows => "--windows",
                        Platform::Macos => "--macos",
                        Platform::Android | Platform::Web => unreachable!(),
                    };
                    eprintln!(
                        "noct build: {flag} selects native host builds only; use --emit-object for cross-target objects"
                    );
                    return 1;
                }
            }
        }
    }
    if noctivue_runtime {
        if !matches!(backend, BackendKind::Auto | BackendKind::Cranelift) {
            eprintln!("noct build: --runtime=noctivue requires the Cranelift backend");
            return 1;
        }
        backend = BackendKind::Cranelift;
        if freestanding {
            eprintln!("noct build: --runtime=noctivue cannot be combined with --freestanding");
            return 1;
        }
        if emit_wasm.is_some() {
            eprintln!("noct build: --runtime=noctivue cannot be combined with --emit-wasm");
            return 1;
        }
        if emit_nir.is_none() {
            match target.as_deref() {
                None => target = Some("x86_64-pc-windows-msvc".to_string()),
                Some("x86_64-pc-windows-msvc") => {}
                Some(triple) => {
                    eprintln!(
                        "noct build: --runtime=noctivue supports x86_64-pc-windows-msvc only, not `{triple}`"
                    );
                    return 1;
                }
            }
        }
    }
    if inputs.is_empty() {
        let entry = crate::cmd_run::default_entry_file();
        if Path::new(entry).is_file() {
            inputs.push(entry);
        } else {
            usage();
            return 1;
        }
    }
    if emit_nir.is_some() && (emit_object.is_some() || emit_wasm.is_some()) {
        eprintln!("noct build: --emit-nir cannot be combined with object or WASM emission");
        return 1;
    }
    if emit_nir.is_some() && out.is_some() {
        eprintln!("noct build: --emit-nir cannot be combined with -o; use --emit-nir=<path>");
        return 1;
    }
    if emit_nir.is_some() && target.is_some() {
        eprintln!("noct build: --emit-nir cannot be combined with --target");
        return 1;
    }
    if emit_object.is_some() && emit_wasm.is_some() {
        eprintln!("noct build: --emit-object and --emit-wasm cannot be combined");
        return 1;
    }
    if skia_gl && (emit_nir.is_some() || emit_object.is_some() || emit_wasm.is_some()) {
        eprintln!("noct build: --skia-gl is only valid when linking a native executable or Android package");
        return 1;
    }
    if (emit_object.is_some() || emit_wasm.is_some()) && out.is_some() {
        eprintln!("noct build: use the artifact emission flag's path instead of -o");
        return 1;
    }
    let android_target = target.as_deref() == Some(ANDROID_TARGET);
    let android_build = android_target && emit_object.is_none() && emit_wasm.is_none();
    if skia_gl && !(android_build || cfg!(any(windows, target_os = "linux"))) {
        eprintln!("noct build: --skia-gl is supported on Windows, Linux, and Android targets");
        return 1;
    }
    if android_format.is_some() && !android_build {
        eprintln!("noct build: --android-format is only valid for Android package builds");
        return 1;
    }
    let android_aab = android_format.as_deref() == Some("aab");
    if android_target && emit_wasm.is_some() {
        eprintln!("noct build: Android package builds cannot be combined with --emit-wasm");
        return 1;
    }
    if target.is_some()
        && emit_object.is_none()
        && emit_wasm.is_none()
        && !android_build
        && !noctivue_runtime
    {
        eprintln!("noct build: --target requires --emit-object or --emit-wasm");
        return 1;
    }
    let android_tools = if android_build {
        if release
            && (std::env::var_os("NOCT_ANDROID_KEYSTORE").is_none()
                || std::env::var_os("NOCT_ANDROID_KEY_ALIAS").is_none()
                || std::env::var_os("NOCT_ANDROID_KEYSTORE_PASSWORD").is_none())
        {
            eprintln!(
                "noct build: release Android signing requires NOCT_ANDROID_KEYSTORE, NOCT_ANDROID_KEY_ALIAS, and NOCT_ANDROID_KEYSTORE_PASSWORD"
            );
            return 1;
        }
        match android_sdk_tools(android_aab) {
            Ok(tools) => Some(tools),
            Err(error) => {
                eprintln!("noct build: {error}");
                return 1;
            }
        }
    } else {
        None
    };
    if frozen && index.is_some() {
        eprintln!(
            "noct build: --frozen cannot be combined with --index because fetching is disabled"
        );
        return 1;
    }
    if emit_wasm.is_some() {
        if matches!(backend, BackendKind::Auto) {
            backend = BackendKind::Wasm;
        } else if !matches!(backend, BackendKind::Wasm) {
            eprintln!("noct build: --emit-wasm requires --backend wasm");
            return 1;
        }
    } else if matches!(backend, BackendKind::Wasm) {
        eprintln!("noct build: --backend wasm requires --emit-wasm");
        return 1;
    }
    if freestanding {
        if emit_object.is_none() {
            eprintln!("noct build: --freestanding requires --emit-object");
            return 1;
        }
        if target.as_deref() != Some("x86_64-unknown-none") {
            eprintln!(
                "noct build: --freestanding currently requires `--target x86_64-unknown-none`"
            );
            return 1;
        }
        if !matches!(backend, BackendKind::Auto | BackendKind::Cranelift) {
            eprintln!("noct build: --freestanding currently requires the Cranelift backend");
            return 1;
        }
        backend = BackendKind::Cranelift;
    }
    // Frozen builds verify exactly the locked store trees, but never fetch.
    let gate = crate::registry::Gate {
        frozen,
        offline,
        index,
    };
    if let Err(message) = validate_package_gate(gate) {
        eprintln!("noct build: {message}");
        return 1;
    }

    let package_root = match std::env::current_dir() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("noct build: cannot resolve project directory: {error}");
            return 1;
        }
    };
    let shim_plan_result = match target.as_deref() {
        Some(target) => crate::package_shims::prepare_for_target(&package_root, target),
        None => crate::package_shims::prepare(&package_root),
    };
    let mut shim_plan = match shim_plan_result {
        Ok(plan) => plan,
        Err(error) => {
            eprintln!("noct build: {error}");
            return 1;
        }
    };

    // ── 1. Frontend → NIR (same front door as `run-vm`) ────────────────
    // Multi-file like `run`/`run-vm`: libraries first, entry last.
    let graph_inputs = inputs
        .iter()
        .map(|input| (*input).to_string())
        .collect::<Vec<_>>();
    let graph_input_refs = graph_inputs.iter().map(String::as_str).collect::<Vec<_>>();
    let graph = match crate::cmd_run::read_module_graph_with_sources(
        &graph_input_refs,
        &shim_plan.module_sources,
    ) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let (source, files) = graph.joined_source();
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(&source, &mut sink);
    let program = parser::parse(&tokens, &mut sink);
    graph.emit_diagnostics(&mut sink);
    if sink.has_errors() {
        crate::cmd_run::print_diagnostics_multi(&files, &source, &sink);
        return 1;
    }
    let program = graph.link(program);
    let program = resolver::resolve(program, &mut sink);
    let module = typeck::typecheck(program, &mut sink);
    if sink.has_errors() {
        crate::cmd_run::print_diagnostics_multi(&files, &source, &sink);
        return 1;
    }
    if !module.native_link_libraries.is_empty() && (emit_object.is_some() || emit_wasm.is_some()) {
        eprintln!(
            "noct build: source `#[link]` attributes require a final native executable link and cannot be used with `--emit-object` or `--emit-wasm`"
        );
        return 1;
    }
    for library in &module.native_link_libraries {
        if !shim_plan.libraries.contains(library) {
            shim_plan.libraries.push(library.clone());
        }
    }
    // Phase 5/M4: native code has no task runtime yet — compiling a
    // task as a plain function would silently run it inline. Refuse
    // loudly; `noct run` (interpreter) is the task-capable backend.
    if let Some(t) = module.functions.iter().find(|f| f.is_task) {
        eprintln!(
            "error: task `{}` requires the async runtime: `noct build` does not support tasks yet (see CONCURRENCY.md §7)",
            t.name
        );
        return 1;
    }
    let nir_module = compiler::nir::lowering::lower(module);

    // ── 1b. `--emit-nir`: stop after lowering and write the `.nvir` dump ──
    // Emission is a leaf: it happens before any staging, codegen, or link,
    // so inspecting IR never pays for (or depends on) a native toolchain.
    // A failed dump is a failed command — no partial file, per NIR.md §7.1.
    if let Some(emit_path) = emit_nir {
        let is_default = emit_path.is_none();
        let out_path = match emit_path {
            Some(explicit) => PathBuf::from(explicit),
            None => match default_artifact_path(
                &files,
                release,
                "target-independent",
                "nir",
                "ir",
                "nvir",
            ) {
                Ok(path) => path,
                Err(error) => {
                    eprintln!("noct build: cannot resolve artifact path: {error}");
                    return 1;
                }
            },
        };
        let meta = compiler::nir::NirText {
            package: manifest_package(),
            imports: files.iter().map(|(path, _)| path.clone()).collect(),
        };
        match compiler::nir::to_nir_text(&nir_module, &meta) {
            Ok(text) => {
                if is_default {
                    if let Err(error) = create_artifact_parent(&out_path) {
                        eprintln!("noct build: {error}");
                        return 1;
                    }
                }
                match std::fs::write(&out_path, text.as_bytes()) {
                    Ok(()) => {
                        println!("wrote {}", out_path.display());
                        return 0;
                    }
                    Err(e) => {
                        eprintln!("noct build: cannot write `{}`: {e}", out_path.display());
                        return 1;
                    }
                }
            }
            Err(e) => {
                eprintln!("noct build: cannot emit NIR: {e}");
                return 1;
            }
        }
    }

    let options = BackendOptions {
        target: target
            .as_ref()
            .map(|triple| TargetSpec::Triple(triple.clone()))
            .unwrap_or(TargetSpec::Host),
        optimization: if release {
            OptimizationLevel::Speed
        } else {
            OptimizationLevel::Default
        },
        intent: intent.unwrap_or(if release {
            CompilationIntent::Production
        } else {
            CompilationIntent::Development
        }),
    };
    let plan = match compiler::backends::planner::plan_backend(backend, &nir_module, &options) {
        Ok(plan) => plan,
        Err(error) => {
            eprintln!("noct build: backend planning failed: {error}");
            return 1;
        }
    };
    if explain_backend {
        eprintln!(
            "noct build: backend planner selected {}: {}",
            plan.backend.as_str(),
            plan.reason
        );
    }

    if let Some(output) = emit_object {
        let is_default = output.is_none();
        let extension = object_extension(target.as_deref());
        let output_path = match output {
            Some(path) => PathBuf::from(path),
            None => match default_artifact_path(
                &files,
                release,
                target.as_deref().unwrap_or("host"),
                plan.backend.as_str(),
                "object",
                extension,
            ) {
                Ok(path) => path,
                Err(error) => {
                    eprintln!("noct build: cannot resolve artifact path: {error}");
                    return 1;
                }
            },
        };
        let artifact = if freestanding {
            match compiler::backends::cranelift::driver::compile_to_freestanding_object_bytes(
                &nir_module,
                &options,
            ) {
                Ok(bytes) => compiler::backends::BackendArtifact {
                    format: ArtifactFormat::NativeObject,
                    target: "x86_64-unknown-none".to_string(),
                    bytes,
                },
                Err(error) => {
                    eprintln!("noct build: object emission failed: {error}");
                    return 1;
                }
            }
        } else if noctivue_runtime {
            match compiler::backends::cranelift::driver::compile_to_noctivue_object_bytes(
                &nir_module,
                &options,
            ) {
                Ok(bytes) => compiler::backends::BackendArtifact {
                    format: ArtifactFormat::NativeObject,
                    target: target
                        .as_deref()
                        .unwrap_or("x86_64-pc-windows-msvc")
                        .to_string(),
                    bytes,
                },
                Err(error) => {
                    eprintln!("noct build: object emission failed: {error}");
                    return 1;
                }
            }
        } else {
            match backends::compile(plan.backend, &nir_module, &options) {
                Ok(artifact) => artifact,
                Err(error) => {
                    report_codegen_error("object emission failed", error, &files, &source);
                    return 1;
                }
            }
        };
        if artifact.format != ArtifactFormat::NativeObject {
            eprintln!(
                "noct build: {} returned a non-object artifact",
                plan.backend.as_str()
            );
            return 1;
        }
        if is_default {
            if let Err(error) = create_artifact_parent(&output_path) {
                eprintln!("noct build: {error}");
                return 1;
            }
        }
        if let Err(error) = std::fs::write(&output_path, artifact.bytes) {
            eprintln!(
                "noct build: cannot write object {}: {error}",
                output_path.display()
            );
            return 1;
        }
        println!("wrote {}", output_path.display());
        return 0;
    }

    if let Some(output) = emit_wasm {
        let is_default = output.is_none();
        let output_path = match output {
            Some(path) => PathBuf::from(path),
            None => match default_artifact_path(
                &files,
                release,
                target.as_deref().unwrap_or("wasm32-unknown-unknown"),
                plan.backend.as_str(),
                "module",
                "wasm",
            ) {
                Ok(path) => path,
                Err(error) => {
                    eprintln!("noct build: cannot resolve artifact path: {error}");
                    return 1;
                }
            },
        };
        let artifact = match backends::compile(plan.backend, &nir_module, &options) {
            Ok(artifact) => artifact,
            Err(error) => {
                report_codegen_error("WASM emission failed", error, &files, &source);
                return 1;
            }
        };
        if artifact.format != ArtifactFormat::WasmModule {
            eprintln!(
                "noct build: {} returned a non-WASM artifact",
                plan.backend.as_str()
            );
            return 1;
        }
        if is_default {
            if let Err(error) = create_artifact_parent(&output_path) {
                eprintln!("noct build: {error}");
                return 1;
            }
        }
        if let Err(error) = std::fs::write(&output_path, artifact.bytes) {
            eprintln!(
                "noct build: cannot write WASM module {}: {error}",
                output_path.display()
            );
            return 1;
        }
        println!("wrote {}", output_path.display());
        return 0;
    }

    if noctivue_runtime {
        if !shim_plan.libraries.is_empty()
            || !shim_plan.cxx_sources.is_empty()
            || !shim_plan.link_files.is_empty()
            || !shim_plan.runtime_files.is_empty()
        {
            eprintln!(
                "noct build: --runtime=noctivue does not support external libraries, C++ shims, or extra runtime files yet"
            );
            return 1;
        }
        let output = out.map(PathBuf::from).unwrap_or_else(|| {
            let stem = inputs
                .last()
                .and_then(|input| Path::new(input).file_stem())
                .unwrap_or_else(|| std::ffi::OsStr::new("app"));
            PathBuf::from(stem).with_extension("exe")
        });
        if let Err(error) = create_artifact_parent(&output) {
            eprintln!("noct build: {error}");
            return 1;
        }
        let object = match compiler::backends::cranelift::driver::compile_to_noctivue_object_bytes(
            &nir_module,
            &options,
        ) {
            Ok(object) => object,
            Err(error) => {
                eprintln!("noct build: code generation failed: {error}");
                return 1;
            }
        };
        return match crate::noctivue_link::link(&object, &output) {
            Ok(()) => {
                println!("wrote {}", output.display());
                0
            }
            Err(error) => {
                eprintln!("noct build: {error}");
                1
            }
        };
    }

    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let binary_name = format!("noctivue_shim_{}_{}", std::process::id(), id);
    let staging = std::env::temp_dir().join(format!("noctivue-build-{}-{id}", std::process::id()));
    if let Err(error) = std::fs::create_dir_all(staging.join("src")) {
        eprintln!(
            "noct build: cannot create staging dir {}: {error}",
            staging.display()
        );
        return 1;
    }
    let mut staging_guard = BuildStaging {
        path: staging.clone(),
        keep: true,
    };
    if let Err(error) =
        crate::package_shims::materialize_generated_sources(&mut shim_plan, &staging)
    {
        eprintln!("noct build: {error}");
        return 1;
    }

    // ── 2. Staging dir + object emission ───────────────────────────────
    // `.obj`, not `.o`: the bytes are COFF either way, but link.exe (via
    // rustc-link-arg) treats `.obj` as an object input unconditionally,
    // while `.o` relies on content sniffing.
    let obj_path = staging.join("module.obj");
    let artifact = match backends::compile(plan.backend, &nir_module, &options) {
        Ok(artifact) => artifact,
        Err(e) => {
            report_codegen_error("codegen failed", e, &files, &source);
            return 1;
        }
    };
    if artifact.format != ArtifactFormat::NativeObject {
        eprintln!(
            "noct build: {} returned a non-object artifact",
            plan.backend.as_str()
        );
        return 1;
    }
    if let Err(e) = std::fs::write(&obj_path, artifact.bytes) {
        eprintln!("noct build: cannot write native object: {e}");
        return 1;
    }

    // ── 3. Shim crate generation ───────────────────────────────────────
    if android_build && !shim_plan.cxx_sources.is_empty() {
        eprintln!(
            "noct build: Android builds currently require C++ shim sources to be prebuilt for `{ANDROID_TARGET}`"
        );
        return 1;
    }
    let mut extra_objects = match compile_cxx_sources(
        &staging,
        &shim_plan.cxx_sources,
        shim_plan.target.as_deref(),
    ) {
        Ok(objects) => objects,
        Err(error) => {
            eprintln!("noct build: C++ shim compilation failed: {error}");
            return 1;
        }
    };
    extra_objects.extend(shim_plan.link_files.iter().cloned());
    if let Err(e) = write_shim(
        &staging,
        &obj_path,
        &extra_objects,
        &shim_plan,
        &binary_name,
        android_build,
        skia_gl,
    ) {
        eprintln!("noct build: cannot write shim crate: {e}");
        return 1;
    }
    // ── 4. Cargo link ──────────────────────────────────────────────────
    // Stdio inherited: a first-time `runtime-native` compile takes a
    // while, and live cargo progress beats a hung-looking silence.
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let profile: &[&str] = if release { &["--release"] } else { &[] };
    let mut cargo_command = std::process::Command::new(&cargo);
    cargo_command
        .arg("build")
        .arg("--quiet")
        .args(profile)
        .current_dir(&staging)
        .env("CARGO_TARGET_DIR", shared_target_dir())
        .env("CARGO_TERM_COLOR", "never");
    if let Some(tools) = &android_tools {
        cargo_command
            .arg("--target")
            .arg(ANDROID_TARGET)
            .env("ANDROID_HOME", &tools.sdk_root)
            .env("ANDROID_SDK_ROOT", &tools.sdk_root)
            .env("ANDROID_NDK_HOME", &tools.ndk_root)
            .env("ANDROID_NDK_ROOT", &tools.ndk_root)
            .env("CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER", &tools.linker)
            .env("CC_aarch64_linux_android", &tools.linker);
    }
    let status = cargo_command.status();
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => {
            eprintln!("noct build: cargo link failed (exit {s})");
            return 1;
        }
        Err(e) => {
            eprintln!("noct build: cannot run `{cargo} build`: {e} (is cargo on PATH?)");
            return 1;
        }
    }

    if android_build {
        let tools = android_tools
            .as_ref()
            .expect("Android SDK tools were validated before compilation");
        let package = match if android_aab {
            package_android_aab(
                &staging,
                &binary_name,
                &package_root,
                tools,
                release,
                &shim_plan.runtime_files,
            )
        } else {
            package_android_apk(
                &staging,
                &binary_name,
                &package_root,
                tools,
                release,
                &shim_plan.runtime_files,
            )
        } {
            Ok(path) => path,
            Err(error) => {
                eprintln!("noct build: {error}");
                return 1;
            }
        };
        let extension = if android_aab { "aab" } else { "apk" };
        let out_path = match out {
            Some(output) => ensure_android_package_suffix(&PathBuf::from(output), extension),
            None => match default_artifact_path(
                &files,
                release,
                ANDROID_TARGET,
                plan.backend.as_str(),
                if android_aab {
                    "android-aab"
                } else {
                    "android-apk"
                },
                extension,
            ) {
                Ok(path) => path,
                Err(error) => {
                    eprintln!("noct build: cannot resolve Android package path: {error}");
                    return 1;
                }
            },
        };
        if let Err(error) = create_artifact_parent(&out_path) {
            eprintln!("noct build: {error}");
            return 1;
        }
        match std::fs::copy(&package, &out_path) {
            Ok(bytes) => println!(
                "Built Android {} {} ({bytes} bytes)",
                if android_aab { "AAB" } else { "APK" },
                out_path.display()
            ),
            Err(error) => {
                eprintln!(
                    "noct build: cannot copy Android package {} to {}: {error}",
                    package.display(),
                    out_path.display()
                );
                return 1;
            }
        }
        staging_guard.keep = false;
        return 0;
    }

    // ── 5. Deliver the binary ──────────────────────────────────────────
    let built_exe = shared_target_dir()
        .join(if release { "release" } else { "debug" })
        .join(format!("{binary_name}{}", std::env::consts::EXE_SUFFIX));
    let out_path = match out {
        // Mirror rustc: `-o foo` on Windows means `foo.exe`.
        Some(o) => ensure_exe_suffix(&PathBuf::from(o)),
        None => {
            let extension = std::env::consts::EXE_SUFFIX.trim_start_matches('.');
            match default_artifact_path(
                &files,
                release,
                "host",
                plan.backend.as_str(),
                "executable",
                extension,
            ) {
                Ok(path) => path,
                Err(error) => {
                    eprintln!("noct build: cannot resolve artifact path: {error}");
                    return 1;
                }
            }
        }
    };
    if let Err(error) = check_runtime_collisions(&out_path, &shim_plan.runtime_files) {
        eprintln!("noct build: {error}");
        return 1;
    }
    if out.is_none() {
        if let Err(error) = create_artifact_parent(&out_path) {
            eprintln!("noct build: {error}");
            return 1;
        }
    }
    match std::fs::copy(&built_exe, &out_path) {
        Ok(n) => {
            println!("Built {} ({n} bytes)", out_path.display());
        }
        Err(e) => {
            eprintln!(
                "noct build: cannot copy {} to {}: {e}",
                built_exe.display(),
                out_path.display()
            );
            return 1;
        }
    }
    let project_root = match std::env::current_dir() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("noct build: cannot resolve project directory: {error}");
            return 1;
        }
    };
    match copy_bundled_assets(&project_root, &out_path) {
        Ok(Some(assets_path)) => {
            println!("copied bundled assets to {}", assets_path.display());
        }
        Ok(None) => {}
        Err(error) => {
            eprintln!("noct build: {error}");
            return 1;
        }
    }
    for runtime in &shim_plan.runtime_files {
        let destination = out_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(&runtime.name);
        if let Some(parent) = destination.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                eprintln!(
                    "noct build: cannot create runtime artifact directory {}: {error}",
                    parent.display()
                );
                return 1;
            }
        }
        if let Err(error) = std::fs::copy(&runtime.source, &destination) {
            eprintln!(
                "noct build: cannot copy runtime artifact {} to {}: {error}",
                runtime.source.display(),
                destination.display()
            );
            return 1;
        }
        println!("copied runtime artifact {}", destination.display());
    }

    // Staging sources served their purpose; the shared target cache (real
    // build time) lives elsewhere and is intentionally kept.
    staging_guard.keep = false;
    0
}

fn ensure_exe_suffix(p: &Path) -> PathBuf {
    if std::env::consts::EXE_SUFFIX.is_empty() {
        return p.to_path_buf();
    }
    match p.extension() {
        Some(_) => p.to_path_buf(),
        None => p.with_extension(std::env::consts::EXE_SUFFIX.trim_start_matches('.')),
    }
}

fn ensure_android_package_suffix(path: &Path, extension: &str) -> PathBuf {
    if path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|candidate| candidate.eq_ignore_ascii_case(extension))
    {
        path.to_path_buf()
    } else {
        path.with_extension(extension)
    }
}

struct AndroidSdkTools {
    sdk_root: PathBuf,
    ndk_root: PathBuf,
    linker: PathBuf,
    aapt2: PathBuf,
    d8: PathBuf,
    zipalign: PathBuf,
    apksigner: PathBuf,
    android_jar: PathBuf,
    target_sdk: u32,
    bundletool: Option<PathBuf>,
}

fn android_sdk_tools(require_bundletool: bool) -> Result<AndroidSdkTools, String> {
    let sdk_root = std::env::var_os("ANDROID_SDK_ROOT")
        .or_else(|| std::env::var_os("ANDROID_HOME"))
        .map(PathBuf::from)
        .ok_or_else(|| {
            "Android builds require ANDROID_SDK_ROOT (or ANDROID_HOME) to point to the Android SDK"
                .to_string()
        })?;
    let ndk_root = if let Some(path) =
        std::env::var_os("ANDROID_NDK_HOME").or_else(|| std::env::var_os("ANDROID_NDK_ROOT"))
    {
        PathBuf::from(path)
    } else {
        latest_android_directory(&sdk_root.join("ndk"), None)?.1
    };
    let host_tag = if cfg!(target_os = "windows") {
        "windows-x86_64"
    } else if cfg!(target_os = "macos") {
        "darwin-x86_64"
    } else {
        "linux-x86_64"
    };
    let linker_name = if cfg!(windows) {
        "aarch64-linux-android26-clang.cmd"
    } else {
        "aarch64-linux-android26-clang"
    };
    let linker = ndk_root
        .join("toolchains")
        .join("llvm")
        .join("prebuilt")
        .join(host_tag)
        .join("bin")
        .join(linker_name);
    if !linker.is_file() {
        return Err(format!(
            "Android NDK linker not found at {}; install a supported NDK or set ANDROID_NDK_HOME",
            linker.display()
        ));
    }

    let (target_sdk, platform_dir) =
        latest_android_directory(&sdk_root.join("platforms"), Some("android-"))?;
    let android_jar = platform_dir.join("android.jar");
    if !android_jar.is_file() {
        return Err(format!(
            "Android platform API {target_sdk} is missing {}",
            android_jar.display()
        ));
    }
    let (_, build_tools) = latest_android_directory(&sdk_root.join("build-tools"), None)?;
    let aapt2 = android_tool(&build_tools, "aapt2");
    let d8 = if cfg!(windows) {
        build_tools.join("d8.bat")
    } else {
        build_tools.join("d8")
    };
    let zipalign = android_tool(&build_tools, "zipalign");
    let apksigner = android_tool(&build_tools, "apksigner");
    for (name, path) in [
        ("aapt2", &aapt2),
        ("d8", &d8),
        ("zipalign", &zipalign),
        ("apksigner", &apksigner),
    ] {
        if !path.is_file() {
            return Err(format!(
                "Android build tool `{name}` not found at {}",
                path.display()
            ));
        }
    }
    let bundletool = if require_bundletool {
        let path = std::env::var_os("BUNDLETOOL_JAR")
            .map(PathBuf::from)
            .ok_or_else(|| {
                "Android AAB builds require BUNDLETOOL_JAR to point to bundletool-all.jar (download bundletool from https://github.com/google/bundletool/releases)".to_string()
            })?;
        if !path.is_file() {
            return Err(format!(
                "bundletool JAR not found at {} (set BUNDLETOOL_JAR to bundletool-all.jar)",
                path.display()
            ));
        }
        Some(path)
    } else {
        None
    };
    Ok(AndroidSdkTools {
        sdk_root,
        ndk_root,
        linker,
        aapt2,
        d8,
        zipalign,
        apksigner,
        android_jar,
        target_sdk,
        bundletool,
    })
}

fn latest_android_directory(parent: &Path, prefix: Option<&str>) -> Result<(u32, PathBuf), String> {
    let entries = std::fs::read_dir(parent).map_err(|error| {
        format!(
            "cannot read Android SDK directory {}: {error}",
            parent.display()
        )
    })?;
    let mut candidates = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            if !entry.file_type().ok()?.is_dir() {
                return None;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let version = prefix
                .and_then(|prefix| name.strip_prefix(prefix))
                .unwrap_or(&name)
                .split('.')
                .next()?
                .parse::<u32>()
                .ok()?;
            Some((version, name, entry.path()))
        })
        .collect::<Vec<_>>();
    candidates.sort_by(|first, second| {
        numeric_version_key(&first.1).cmp(&numeric_version_key(&second.1))
    });
    candidates
        .pop()
        .map(|(version, _, path)| (version, path))
        .ok_or_else(|| format!("no Android SDK component found in {}", parent.display()))
}

fn numeric_version_key(value: &str) -> Vec<u32> {
    value
        .split(|character: char| !character.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .filter_map(|part| part.parse().ok())
        .collect()
}

fn android_tool(directory: &Path, name: &str) -> PathBuf {
    let suffix = if cfg!(windows) { ".exe" } else { "" };
    let candidate = directory.join(format!("{name}{suffix}"));
    if candidate.is_file() {
        candidate
    } else if cfg!(windows) && name == "apksigner" {
        directory.join("apksigner.bat")
    } else {
        candidate
    }
}

fn external_command(path: &Path) -> std::process::Command {
    if cfg!(windows)
        && path
            .extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                extension.eq_ignore_ascii_case("bat") || extension.eq_ignore_ascii_case("cmd")
            })
    {
        let mut command = std::process::Command::new("cmd");
        command.arg("/C").arg(path);
        command
    } else {
        std::process::Command::new(path)
    }
}

fn run_external(mut command: std::process::Command, description: &str) -> Result<(), String> {
    let status = command
        .status()
        .map_err(|error| format!("cannot run {description}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{description} failed (exit {status})"))
    }
}

fn android_application_id() -> String {
    let name = manifest_package()
        .map(|(name, _)| name)
        .unwrap_or_else(|| "app".to_string());
    let mut suffix = name
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || character == '_' {
                character.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect::<String>();
    if suffix
        .chars()
        .next()
        .map_or(true, |character| !character.is_ascii_alphabetic())
    {
        suffix.insert_str(0, "app_");
    }
    format!("org.noctivue.{suffix}")
}

fn android_debug_keystore() -> Result<PathBuf, String> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .ok_or_else(|| {
            "cannot locate the user home directory for the Android debug key".to_string()
        })?;
    let keystore = home.join(".android").join("debug.keystore");
    if !keystore.is_file() {
        let parent = keystore
            .parent()
            .ok_or_else(|| "cannot resolve Android debug keystore directory".to_string())?;
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        let mut command = std::process::Command::new("keytool");
        command
            .arg("-genkeypair")
            .arg("-v")
            .arg("-keystore")
            .arg(&keystore)
            .arg("-storepass")
            .arg("android")
            .arg("-alias")
            .arg("androiddebugkey")
            .arg("-keypass")
            .arg("android")
            .arg("-keyalg")
            .arg("RSA")
            .arg("-keysize")
            .arg("2048")
            .arg("-validity")
            .arg("10000")
            .arg("-dname")
            .arg("CN=Android Debug,O=Android,C=US")
            .arg("-noprompt");
        run_external(command, "Android debug keystore generation")?;
    }
    Ok(keystore)
}

fn link_android_native_module(
    staging: &Path,
    binary_name: &str,
    project_root: &Path,
    tools: &AndroidSdkTools,
    release: bool,
    proto_format: bool,
    runtime_files: &[crate::package_shims::RuntimeFile],
) -> Result<PathBuf, String> {
    let build_profile = if release { "release" } else { "debug" };
    let library_name = format!("lib{binary_name}.so");
    let built_library = shared_target_dir()
        .join(ANDROID_TARGET)
        .join(build_profile)
        .join(&library_name);
    if !built_library.is_file() {
        return Err(format!(
            "Android shared library was not produced at {}",
            built_library.display()
        ));
    }
    let generated_assets = staging.join("generated-app-assets");
    crate::app_assets::generate_icon_assets(project_root, &generated_assets)?;
    let runtime_assets = staging.join("generated-android-runtime-assets");
    let runtime_asset_count =
        crate::app_assets::generate_android_runtime_assets(project_root, &runtime_assets)?;
    let icon_resources = generated_assets
        .join("app-icons")
        .join("android")
        .join("res");
    let compiled_icons = staging.join("app-icon-resources.zip");
    let mut compile_icons = external_command(&tools.aapt2);
    compile_icons
        .arg("compile")
        .arg("--dir")
        .arg(&icon_resources)
        .arg("-o")
        .arg(&compiled_icons);
    run_external(compile_icons, "aapt2 app icon resource compilation")?;

    let manifest = staging.join("AndroidManifest.xml");
    let package_id = android_application_id();
    let manifest_contents = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <manifest xmlns:android=\"http://schemas.android.com/apk/res/android\" package=\"{package_id}\">\n\
           <uses-sdk android:minSdkVersion=\"26\" android:targetSdkVersion=\"{}\" />\n\
           <application android:label=\"Noctivue\" android:icon=\"@mipmap/ic_launcher\" android:roundIcon=\"@mipmap/ic_launcher_round\" android:hasCode=\"true\" android:extractNativeLibs=\"true\" android:theme=\"@android:style/Theme.Material.NoActionBar\">\n\
             <activity android:name=\"org.noctivue.runtime.NoctivueActivity\" android:configChanges=\"orientation|keyboardHidden|screenSize|smallestScreenSize|screenLayout|uiMode|density\" android:exported=\"true\" android:windowSoftInputMode=\"adjustResize\">\n\
               <meta-data android:name=\"android.app.lib_name\" android:value=\"{}\" />\n\
               <intent-filter>\n\
                 <action android:name=\"android.intent.action.MAIN\" />\n\
                 <category android:name=\"android.intent.category.LAUNCHER\" />\n\
               </intent-filter>\n\
             </activity>\n\
           </application>\n\
         </manifest>\n",
        tools.target_sdk,
        binary_name
    );
    std::fs::write(&manifest, manifest_contents)
        .map_err(|error| format!("cannot write Android manifest: {error}"))?;

    let base_apk = staging.join("base.apk");
    let mut link = external_command(&tools.aapt2);
    link.arg("link")
        .arg("--auto-add-overlay")
        .arg("--manifest")
        .arg(&manifest)
        .arg("-I")
        .arg(&tools.android_jar)
        .arg("--min-sdk-version")
        .arg("26")
        .arg("--target-sdk-version")
        .arg(tools.target_sdk.to_string())
        .arg("--version-code")
        .arg("1")
        .arg("--version-name")
        .arg("0.0.1")
        .arg("-R")
        .arg(&compiled_icons)
        .arg("-o")
        .arg(&base_apk);
    if proto_format {
        link.arg("--proto-format");
    }
    let assets = project_root.join("assets");
    if assets.is_dir() {
        link.arg("-A").arg(&assets);
    }
    if runtime_asset_count > 0 {
        link.arg("-A").arg(&runtime_assets);
    }
    run_external(link, "aapt2 NativeActivity manifest packaging")?;
    add_android_accessibility_bridge(staging, &base_apk, tools)?;

    let library_relative = PathBuf::from("lib").join("arm64-v8a").join(&library_name);
    let mut library_paths = vec![(built_library, library_relative)];
    for runtime in runtime_files {
        let name = Path::new(&runtime.name)
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| *name == runtime.name)
            .ok_or_else(|| {
                format!(
                    "Android runtime library name `{}` must be a plain filename",
                    runtime.name
                )
            })?;
        library_paths.push((
            runtime.source.clone(),
            PathBuf::from("lib").join("arm64-v8a").join(name),
        ));
    }
    let mut apk_library_paths = Vec::new();
    for (source, relative) in library_paths {
        let destination = staging.join(&relative);
        let parent = destination
            .parent()
            .ok_or_else(|| "cannot resolve Android library staging directory".to_string())?;
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create Android library staging directory: {error}"))?;
        std::fs::copy(&source, &destination).map_err(|error| {
            format!(
                "cannot stage Android shared library {}: {error}",
                source.display()
            )
        })?;
        apk_library_paths.push(relative);
    }
    let jar = std::env::var_os("JAR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "jar.exe" } else { "jar" }));
    let mut add_library = external_command(&jar);
    add_library.arg("uf").arg(&base_apk).arg("-C").arg(staging);
    for path in apk_library_paths {
        add_library.arg(path.as_os_str());
    }
    run_external(
        add_library,
        "adding NativeActivity shared library to Android package",
    )?;

    Ok(base_apk)
}

fn add_android_accessibility_bridge(
    staging: &Path,
    apk: &Path,
    tools: &AndroidSdkTools,
) -> Result<(), String> {
    let java_source = staging
        .join("android-bridge-source")
        .join("org")
        .join("noctivue")
        .join("runtime")
        .join("NoctivueActivity.java");
    let source_dir = java_source
        .parent()
        .ok_or_else(|| "cannot resolve Android bridge source directory".to_string())?;
    std::fs::create_dir_all(source_dir)
        .map_err(|error| format!("cannot create Android Java source directory: {error}"))?;
    std::fs::write(
        &java_source,
        include_str!("../android/NoctivueActivity.java"),
    )
    .map_err(|error| format!("cannot stage Android accessibility bridge source: {error}"))?;
    let classes_dir = staging.join("android-bridge-classes");
    std::fs::create_dir_all(&classes_dir)
        .map_err(|error| format!("cannot create Android Java classes directory: {error}"))?;
    let javac = std::env::var_os("JAVAC")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "javac.exe" } else { "javac" }));
    let mut compile = external_command(&javac);
    compile
        .args(["-source", "8", "-target", "8", "-bootclasspath"])
        .arg(&tools.android_jar)
        .arg("-d")
        .arg(&classes_dir)
        .arg(&java_source);
    run_external(compile, "Android accessibility bridge Java compilation")?;

    let package_classes = classes_dir.join("org").join("noctivue").join("runtime");
    let class_files = std::fs::read_dir(&package_classes)
        .map_err(|error| format!("cannot list Android Java bridge classes: {error}"))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "class")
        })
        .collect::<Vec<_>>();
    if class_files.is_empty() {
        return Err("Android accessibility bridge compilation produced no class files".to_string());
    }
    let dex_dir = staging.join("android-bridge-dex");
    std::fs::create_dir_all(&dex_dir)
        .map_err(|error| format!("cannot create Android dex directory: {error}"))?;
    let mut dex = external_command(&tools.d8);
    dex.arg("--min-api")
        .arg("26")
        .arg("--lib")
        .arg(&tools.android_jar)
        .arg("--output")
        .arg(&dex_dir)
        .args(&class_files);
    run_external(dex, "Android accessibility bridge dex compilation")?;
    let classes_dex = dex_dir.join("classes.dex");
    if !classes_dex.is_file() {
        return Err(
            "Android accessibility bridge compiler did not produce classes.dex".to_string(),
        );
    }
    let jar = std::env::var_os("JAR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "jar.exe" } else { "jar" }));
    let mut add_dex = external_command(&jar);
    add_dex
        .arg("uf")
        .arg(apk)
        .arg("-C")
        .arg(&dex_dir)
        .arg("classes.dex");
    run_external(
        add_dex,
        "adding Android accessibility bridge dex to package",
    )
}

fn package_android_apk(
    staging: &Path,
    binary_name: &str,
    project_root: &Path,
    tools: &AndroidSdkTools,
    release: bool,
    runtime_files: &[crate::package_shims::RuntimeFile],
) -> Result<PathBuf, String> {
    let base_apk = link_android_native_module(
        staging,
        binary_name,
        project_root,
        tools,
        release,
        false,
        runtime_files,
    )?;
    let aligned_apk = staging.join("aligned.apk");
    let mut align = external_command(&tools.zipalign);
    align
        .args(["-f", "-p", "4"])
        .arg(&base_apk)
        .arg(&aligned_apk);
    run_external(align, "Android APK alignment")?;

    let signed_apk = staging.join("signed.apk");
    let mut sign = external_command(&tools.apksigner);
    sign.arg("sign");
    if release {
        let keystore = std::env::var_os("NOCT_ANDROID_KEYSTORE")
            .map(PathBuf::from)
            .ok_or_else(|| "release APK signing requires NOCT_ANDROID_KEYSTORE".to_string())?;
        let alias = std::env::var("NOCT_ANDROID_KEY_ALIAS")
            .map_err(|_| "release APK signing requires NOCT_ANDROID_KEY_ALIAS".to_string())?;
        if std::env::var_os("NOCT_ANDROID_KEYSTORE_PASSWORD").is_none() {
            return Err(
                "release APK signing requires NOCT_ANDROID_KEYSTORE_PASSWORD in the environment"
                    .to_string(),
            );
        }
        sign.arg("--ks")
            .arg(keystore)
            .arg("--ks-key-alias")
            .arg(alias)
            .arg("--ks-pass")
            .arg("env:NOCT_ANDROID_KEYSTORE_PASSWORD")
            .arg("--key-pass")
            .arg(if std::env::var_os("NOCT_ANDROID_KEY_PASSWORD").is_some() {
                "env:NOCT_ANDROID_KEY_PASSWORD"
            } else {
                "env:NOCT_ANDROID_KEYSTORE_PASSWORD"
            });
    } else {
        sign.arg("--ks")
            .arg(android_debug_keystore()?)
            .arg("--ks-key-alias")
            .arg("androiddebugkey")
            .arg("--ks-pass")
            .arg("pass:android")
            .arg("--key-pass")
            .arg("pass:android");
    }
    sign.arg("--out").arg(&signed_apk).arg(&aligned_apk);
    run_external(sign, "Android APK signing")?;
    let mut verify = external_command(&tools.apksigner);
    verify.arg("verify").arg("--verbose").arg(&signed_apk);
    run_external(verify, "Android APK signature verification")?;
    Ok(signed_apk)
}

fn package_android_aab(
    staging: &Path,
    binary_name: &str,
    project_root: &Path,
    tools: &AndroidSdkTools,
    release: bool,
    runtime_files: &[crate::package_shims::RuntimeFile],
) -> Result<PathBuf, String> {
    let module_apk = link_android_native_module(
        staging,
        binary_name,
        project_root,
        tools,
        release,
        true,
        runtime_files,
    )?;
    let module_dir = staging.join("aab-module");
    std::fs::create_dir_all(&module_dir)
        .map_err(|error| format!("cannot create Android app-bundle module: {error}"))?;
    let jar = std::env::var_os("JAR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "jar.exe" } else { "jar" }));
    let mut extract = external_command(&jar);
    extract.arg("xf").arg(&module_apk).current_dir(&module_dir);
    run_external(extract, "extracting Android app-bundle module")?;
    let manifest = module_dir.join("AndroidManifest.xml");
    let manifest_dir = module_dir.join("manifest");
    std::fs::create_dir_all(&manifest_dir)
        .map_err(|error| format!("cannot create Android app-bundle manifest directory: {error}"))?;
    std::fs::rename(&manifest, manifest_dir.join("AndroidManifest.xml"))
        .map_err(|error| format!("cannot stage Android app-bundle manifest: {error}"))?;

    let module_zip = staging.join("base.zip");
    let mut archive = external_command(&jar);
    archive
        .arg("cMf")
        .arg(&module_zip)
        .arg("-C")
        .arg(&module_dir)
        .arg(".");
    run_external(archive, "creating Android app-bundle module archive")?;

    let bundletool = tools
        .bundletool
        .as_ref()
        .expect("bundletool is validated before AAB packaging");
    let java = std::env::var_os("JAVA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "java.exe" } else { "java" }));
    let unsigned_bundle = staging.join("unsigned.aab");
    let mut build = external_command(&java);
    build
        .arg("-jar")
        .arg(bundletool)
        .arg("build-bundle")
        .arg(format!("--modules={}", module_zip.display()))
        .arg(format!("--output={}", unsigned_bundle.display()))
        .arg("--overwrite");
    run_external(build, "building Android App Bundle with bundletool")?;

    let signed_bundle = staging.join("signed.aab");
    let mut sign = external_command(&PathBuf::from(if cfg!(windows) {
        "jarsigner.exe"
    } else {
        "jarsigner"
    }));
    sign.arg("-keystore");
    if release {
        let keystore = std::env::var_os("NOCT_ANDROID_KEYSTORE")
            .map(PathBuf::from)
            .ok_or_else(|| "release Android signing requires NOCT_ANDROID_KEYSTORE".to_string())?;
        sign.arg(keystore)
            .arg("-storepass:env")
            .arg("NOCT_ANDROID_KEYSTORE_PASSWORD")
            .arg("-keypass:env")
            .arg(if std::env::var_os("NOCT_ANDROID_KEY_PASSWORD").is_some() {
                "NOCT_ANDROID_KEY_PASSWORD"
            } else {
                "NOCT_ANDROID_KEYSTORE_PASSWORD"
            })
            .arg("-signedjar")
            .arg(&signed_bundle)
            .arg(&unsigned_bundle)
            .arg(std::env::var("NOCT_ANDROID_KEY_ALIAS").map_err(|_| {
                "release Android signing requires NOCT_ANDROID_KEY_ALIAS".to_string()
            })?);
    } else {
        sign.arg(android_debug_keystore()?)
            .arg("-storepass")
            .arg("android")
            .arg("-keypass")
            .arg("android")
            .arg("-signedjar")
            .arg(&signed_bundle)
            .arg(&unsigned_bundle)
            .arg("androiddebugkey");
    }
    run_external(sign, "signing Android App Bundle")?;
    let jarsigner = PathBuf::from(if cfg!(windows) {
        "jarsigner.exe"
    } else {
        "jarsigner"
    });
    let mut verify = external_command(&jarsigner);
    verify.arg("-verify").arg(&signed_bundle);
    run_external(verify, "Android App Bundle signature verification")?;
    Ok(signed_bundle)
}

struct BuildStaging {
    path: PathBuf,
    keep: bool,
}

impl Drop for BuildStaging {
    fn drop(&mut self) {
        if self.keep {
            eprintln!("noct build: staging kept at {}", self.path.display());
        } else {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

fn check_runtime_collisions(
    executable: &Path,
    runtime_files: &[crate::package_shims::RuntimeFile],
) -> Result<(), String> {
    for runtime in runtime_files {
        if executable.file_name() == Some(std::ffi::OsStr::new(&runtime.name)) {
            return Err(format!(
                "runtime artifact `{}` would overwrite the executable",
                runtime.name
            ));
        }
    }
    Ok(())
}

fn compile_cxx_sources(
    staging: &Path,
    sources: &[crate::package_shims::CxxSource],
    target: Option<&str>,
) -> Result<Vec<PathBuf>, String> {
    if sources.is_empty() {
        return Ok(Vec::new());
    }
    let compiler = std::env::var_os("CXX").unwrap_or_else(|| {
        let msvc_target = target
            .map(|target| target.contains("msvc"))
            .unwrap_or(cfg!(target_env = "msvc"));
        if msvc_target {
            "cl".into()
        } else {
            "c++".into()
        }
    });
    let compiler_text = compiler.to_string_lossy();
    let compiler_name = Path::new(compiler_text.as_ref())
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let msvc = matches!(
        compiler_name.as_str(),
        "cl.exe" | "cl" | "clang-cl.exe" | "clang-cl"
    );
    let asan = !msvc
        && cfg!(target_os = "linux")
        && std::env::var("NOCT_CXX_SHIM_ASAN")
            .map(|value| value == "1")
            .unwrap_or(false);
    if target.is_some_and(|target| target.contains("msvc")) && !msvc {
        return Err(format!(
            "C++ compiler `{compiler_text}` is not MSVC-compatible; use `cl` or `clang-cl` for this target"
        ));
    }
    if target.is_some_and(|target| !target.contains("msvc")) && msvc {
        return Err(format!(
            "MSVC C++ compiler `{compiler_text}` cannot compile for target `{}`",
            target.unwrap_or("unknown")
        ));
    }
    let windows_target = target
        .map(|target| target.contains("windows"))
        .unwrap_or(cfg!(windows));
    let extension = if windows_target { "obj" } else { "o" };
    let mut objects = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let object = staging.join(format!("cxx-shim-{index}.{extension}"));
        let mut command = std::process::Command::new(&compiler);
        if msvc {
            let include_root = cxx_compatible_path(&source.include_root)?;
            let object_path = cxx_compatible_path(&object)?;
            let source_path = cxx_compatible_path(&source.source)?;
            let include_root = include_root.to_str().ok_or_else(|| {
                format!(
                    "C++ include path is not representable for MSVC: {}",
                    include_root.display()
                )
            })?;
            let object_path = object_path.to_str().ok_or_else(|| {
                format!(
                    "C++ object path is not representable for MSVC: {}",
                    object_path.display()
                )
            })?;
            let source_path = source_path.to_str().ok_or_else(|| {
                format!(
                    "C++ source path is not representable for MSVC: {}",
                    source_path.display()
                )
            })?;
            command
                .arg("/nologo")
                .arg("/std:c++17")
                .arg("/EHsc")
                .arg("/c")
                .arg(format!("/I{include_root}"))
                .arg(format!("/Fo{object_path}"))
                .arg(source_path);
        } else {
            let include_root = cxx_compatible_path(&source.include_root)?;
            let source_path = cxx_compatible_path(&source.source)?;
            let object_path = cxx_compatible_path(&object)?;
            command
                .arg("-std=c++17")
                .arg("-c")
                .arg("-I")
                .arg(include_root)
                .arg(source_path)
                .arg("-o")
                .arg(object_path);
            if asan {
                command
                    .arg("-fsanitize=address")
                    .arg("-fno-omit-frame-pointer");
            }
        }
        let status = command.status().map_err(|error| {
            format!(
                "cannot run C++ compiler `{}`: {error} (set CXX to a C++17 compiler)",
                compiler_text
            )
        })?;
        if !status.success() {
            return Err(format!(
                "C++ compiler `{}` exited with {status} while compiling {}",
                compiler_text,
                source.source.display()
            ));
        }
        objects.push(object);
    }
    Ok(objects)
}

fn cxx_compatible_path(path: &Path) -> Result<PathBuf, String> {
    if !cfg!(windows) {
        return Ok(path.to_path_buf());
    }
    let path_text = path.to_str().ok_or_else(|| {
        format!(
            "path is not representable as UTF-8 for the C++ compiler: {}",
            path.display()
        )
    })?;
    if let Some(normalized) = normalize_windows_cxx_path(path_text) {
        return Ok(PathBuf::from(normalized));
    }
    Ok(path.to_path_buf())
}

fn normalize_windows_cxx_path(path: &str) -> Option<String> {
    if let Some(unc_path) = path.strip_prefix(r"\\?\UNC\") {
        return Some(format!(r"\\{unc_path}"));
    }
    let drive_path = path.strip_prefix(r"\\?\")?;
    (drive_path.as_bytes().get(1) == Some(&b':')).then(|| drive_path.to_string())
}

fn cargo_directive_path(path: &Path) -> std::io::Result<&str> {
    let text = path.to_str().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!(
                "Cargo link path is not representable as UTF-8: {}",
                path.display()
            ),
        )
    })?;
    if text.contains('\n') || text.contains('\r') {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("Cargo link path contains a line break: {}", path.display()),
        ));
    }
    Ok(text)
}

fn toml_basic_string(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    for character in value.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\u{0008}' => quoted.push_str("\\b"),
            '\t' => quoted.push_str("\\t"),
            '\n' => quoted.push_str("\\n"),
            '\u{000c}' => quoted.push_str("\\f"),
            '\r' => quoted.push_str("\\r"),
            character if character.is_control() && (character as u32) <= 0xffff => {
                use std::fmt::Write as _;
                write!(quoted, "\\u{:04X}", character as u32).expect("write to string");
            }
            character if character.is_control() => {
                use std::fmt::Write as _;
                write!(quoted, "\\U{:08X}", character as u32).expect("write to string");
            }
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

fn write_shim(
    staging: &Path,
    obj_path: &Path,
    extra_objects: &[PathBuf],
    plan: &crate::package_shims::NativeShimPlan,
    binary_name: &str,
    android: bool,
    skia_gl: bool,
) -> std::io::Result<()> {
    let runtime_dir = runtime_native_dir();
    // TOML needs `\\` on Windows — `to_string_lossy` gives single
    // backslashes, which TOML would read as escapes. Debug-escape the path
    // (`{:?}`) to get valid TOML string syntax on every platform.
    let mut runtime_features = Vec::new();
    if !plan.wasm_rust.is_empty() {
        runtime_features.push("\"wasm\"");
    }
    if skia_gl {
        runtime_features.push("\"skia-gl\"");
    }
    let runtime_features = if runtime_features.is_empty() {
        String::new()
    } else {
        format!(", features = [{}]", runtime_features.join(", "))
    };
    let runtime_dir_text = runtime_dir.to_str().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "runtime-native path is not representable as UTF-8 for Cargo.toml",
        )
    })?;
    let lib_section = if android {
        "[lib]\ncrate-type = [\"cdylib\"]\n\n"
    } else {
        ""
    };
    let manifest = format!(
        "[package]\nname = {}\nversion = \"0.0.0\"\nedition = \"2021\"\n\n{lib_section}[dependencies]\nruntime-native = {{ path = {}{runtime_features} }}\n",
        toml_basic_string(binary_name),
        toml_basic_string(runtime_dir_text),
    );
    let mut f = std::fs::File::create(staging.join("Cargo.toml"))?;
    f.write_all(manifest.as_bytes())?;
    let checkout_lockfile = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("Cargo.lock");
    if checkout_lockfile.is_file() {
        std::fs::copy(checkout_lockfile, staging.join("Cargo.lock"))?;
    }

    let source_file = if android { "lib.rs" } else { "main.rs" };
    let mut f = std::fs::File::create(staging.join("src").join(source_file))?;
    f.write_all(
        b"// GENERATED by `noct build` - do not edit.\n\
          extern \"C\" { fn noctivue_main() -> i64; }\n",
    )?;
    writeln!(
        f,
        "struct RuntimeRoot(*const ());\n\
         // Retain archive symbols; these immutable addresses are never dereferenced.\n\
         unsafe impl Sync for RuntimeRoot {{}}\n\
         #[used]\nstatic ROOT_RUNTIME: [RuntimeRoot; {}] = [",
        compiler::backends::cranelift::abi::RUNTIME_IMPORTS.len()
    )?;
    for (symbol, _, _) in compiler::backends::cranelift::abi::RUNTIME_IMPORTS.iter() {
        writeln!(f, "    RuntimeRoot(runtime_native::{symbol} as *const ()),")?;
    }
    f.write_all(
        b"];\n\
          #[cfg(windows)]\n\
          #[used]\n\
          static ROOT_GUI_RUNTIME: [RuntimeRoot; 2] = [\n\
              RuntimeRoot(runtime_native::gui_windows::noctivue_gui_wait_message_timeout as *const ()),\n\
              RuntimeRoot(runtime_native::gui_windows::noctivue_gui_monotonic_time_ms as *const ()),\n\
          ];\n\
          #[cfg(any(target_os = \"android\", target_os = \"linux\", target_os = \"macos\"))]\n\
          #[used]\n\
          static ROOT_GUI_RUNTIME: [RuntimeRoot; 2] = [\n\
              RuntimeRoot(runtime_native::gui_native::noctivue_gui_wait_message_timeout as *const ()),\n\
              RuntimeRoot(runtime_native::gui_native::noctivue_gui_monotonic_time_ms as *const ()),\n\
          ];\n",
    )?;
    if android {
        f.write_all(
            b"#[cfg(target_os = \"android\")]\n\
              #[used]\n\
              static ROOT_ANDROID_ACCESSIBILITY: [RuntimeRoot; 2] = [\n\
                  RuntimeRoot(runtime_native::gui_native::Java_org_noctivue_runtime_NoctivueActivity_nativeNodeData as *const ()),\n\
                  RuntimeRoot(runtime_native::gui_native::Java_org_noctivue_runtime_NoctivueActivity_nativePerformAction as *const ()),\n\
              ];\n\
              #[no_mangle]\n\
              pub fn android_main(app: runtime_native::gui_native::AndroidApp) {\n\
                  std::hint::black_box(&ROOT_RUNTIME);\n\
                #[cfg(any(windows, target_os = \"android\", target_os = \"linux\", target_os = \"macos\"))]\n\
                std::hint::black_box(&ROOT_GUI_RUNTIME);\n\
                  std::hint::black_box(&ROOT_ANDROID_ACCESSIBILITY);\n\
                  if let Err(error) = runtime_native::gui_native::set_android_app(app) {\n\
                      eprintln!(\"Noctivue Android startup failed ({error})\");\n\
                      return;\n\
                  }\n\
                  let _ = unsafe { noctivue_main() };\n\
                  if let Err(error) = runtime_native::gui_native::clear_android_app() {\n\
                      eprintln!(\"Noctivue Android cleanup failed ({error})\");\n\
                  }\n\
                  runtime_native::noctivue_rt_shutdown();\n\
              }\n",
        )?;
    } else {
        f.write_all(
            b"fn main() {\n\
                  std::hint::black_box(&ROOT_RUNTIME);\n\
                  #[cfg(any(windows, target_os = \"android\", target_os = \"linux\", target_os = \"macos\"))]\n\
                  std::hint::black_box(&ROOT_GUI_RUNTIME);\n\
                  let status = unsafe { noctivue_main() };\n\
                  let mut stdout = std::io::stdout();\n\
                  if let Err(error) = std::io::Write::flush(&mut stdout) {\n\
                      eprintln!(\"runtime error: failed to flush stdout: {error}\");\n\
                      runtime_native::noctivue_rt_shutdown();\n\
                      std::process::exit(1);\n\
                  }\n\
                  if !(0..=255).contains(&status) {\n\
                      eprintln!(\"runtime error: main exit code {status} is outside 0..=255\");\n\
                      runtime_native::noctivue_rt_shutdown();\n\
                      std::process::exit(1);\n\
                  }\n\
                  runtime_native::noctivue_rt_shutdown();\n\
                  std::process::exit(status as i32);\n\
              }\n",
        )?;
    }
    for binding in plan.wasm_rust.iter().chain(&plan.foreign_rust) {
        f.write_all(binding.as_bytes())?;
    }

    // Absolute object path: the build script runs with CWD = staging, but
    // absolutize anyway — relative link-args break the moment cargo wraps
    // the invocation. The `{{}}` renders a literal `{}` into the GENERATED
    // build.rs (NOT `{:?}`: cargo passes `rustc-link-arg` values to the
    // linker verbatim, so quotes from `{:?}` would become part of the
    // filename and link.exe would fail with LNK1104 — learned the hard
    // way). The outer `{:?}` still emits the path as a quoted Rust string
    // literal in the generated source, which is correct there.
    let mut f = std::fs::File::create(staging.join("build.rs"))?;
    writeln!(f, "fn main() {{")?;
    writeln!(f, "    println!(\"cargo:rerun-if-changed=build.rs\");")?;
    for object in std::iter::once(obj_path).chain(extra_objects.iter().map(PathBuf::as_path)) {
        let object_text = cargo_directive_path(object)?;
        writeln!(
            f,
            "    println!(\"cargo:rerun-if-changed={{}}\", {:?});",
            object_text
        )?;
        writeln!(
            f,
            "    println!(\"cargo:rustc-link-arg={{}}\", {:?});",
            object_text
        )?;
    }
    if !plan.cxx_sources.is_empty() && !cfg!(target_env = "msvc") {
        // GNU linkers scan left-to-right; C++ runtimes must follow the shim objects.
        let cxx_runtime = if cfg!(target_os = "macos") {
            "-lc++"
        } else {
            "-lstdc++"
        };
        writeln!(
            f,
            "    println!(\"cargo:rustc-link-arg={{}}\", {:?});",
            cxx_runtime
        )?;
        if cfg!(all(windows, target_env = "gnu")) {
            for runtime in [
                "-lmingw32",
                "-lgcc_s",
                "-lgcc",
                "-lmingwex",
                "-lmsvcrt",
                "-lkernel32",
                "-lpthread",
                "-ladvapi32",
                "-lshell32",
                "-luser32",
                "-lkernel32",
                "-lmingw32",
                "-lgcc_s",
                "-lgcc",
                "-lmingwex",
                "-lmsvcrt",
                "-lkernel32",
            ] {
                writeln!(
                    f,
                    "    println!(\"cargo:rustc-link-arg={{}}\", {:?});",
                    runtime
                )?;
            }
        }
    }
    for path in &plan.search_paths {
        let path_text = cargo_directive_path(path)?;
        writeln!(
            f,
            "    println!(\"cargo:rustc-link-search=native={{}}\", {:?});",
            path_text
        )?;
    }
    for library in &plan.libraries {
        writeln!(
            f,
            "    println!(\"cargo:rustc-link-lib={{}}\", {:?});",
            library
        )?;
    }
    for flag in &plan.flags {
        writeln!(
            f,
            "    println!(\"cargo:rustc-link-arg={{}}\", {:?});",
            flag
        )?;
    }
    if cfg!(target_os = "linux")
        && std::env::var("NOCT_CXX_SHIM_ASAN")
            .map(|value| value == "1")
            .unwrap_or(false)
    {
        writeln!(
            f,
            "    println!(\"cargo:rustc-link-arg={{}}\", {:?});",
            "-fsanitize=address"
        )?;
        writeln!(
            f,
            "    println!(\"cargo:rustc-link-arg={{}}\", {:?});",
            "-lasan"
        )?;
    }
    if !plan.runtime_files.is_empty() && cfg!(target_os = "linux") {
        writeln!(
            f,
            "    println!(\"cargo:rustc-link-arg={{}}\", {:?});",
            "-Wl,-rpath,$ORIGIN"
        )?;
    } else if !plan.runtime_files.is_empty() && cfg!(target_os = "macos") {
        writeln!(
            f,
            "    println!(\"cargo:rustc-link-arg={{}}\", {:?});",
            "-Wl,-rpath,@loader_path"
        )?;
    }
    writeln!(f, "}}")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_native_dir_prefers_the_sdk_then_the_override() {
        let root = std::env::temp_dir().join(format!(
            "noct-runtime-native-resolve-{}",
            std::process::id()
        ));
        let exe_dir = root.join("sdk").join("bin");
        let sdk_runtime = root
            .join("sdk")
            .join("lib")
            .join("noctivue")
            .join("runtime-native");
        std::fs::create_dir_all(&sdk_runtime).unwrap();
        std::fs::create_dir_all(&exe_dir).unwrap();
        let dev = root.join("dev").join("runtime-native");

        assert_eq!(
            resolve_runtime_native(None, Some(&exe_dir), dev.clone()),
            exe_dir
                .join("..")
                .join("lib")
                .join("noctivue")
                .join("runtime-native")
        );
        assert_eq!(
            resolve_runtime_native(Some(sdk_runtime.clone()), Some(&exe_dir), dev.clone()),
            sdk_runtime
        );
        assert_eq!(resolve_runtime_native(None, None, dev.clone()), dev);

        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn native_object_extension_uses_the_requested_target() {
        assert_eq!(object_extension(Some("x86_64-unknown-linux-gnu")), "o");
        assert_eq!(object_extension(Some("x86_64-pc-windows-msvc")), "obj");
        assert_eq!(
            object_extension(None),
            if cfg!(windows) { "obj" } else { "o" }
        );
    }

    #[test]
    fn platform_flags_are_short_and_map_to_default_targets() {
        assert_eq!(parse_platform_flag("--android"), Some(Platform::Android));
        assert_eq!(parse_platform_flag("--linux"), Some(Platform::Linux));
        assert_eq!(parse_platform_flag("--windows"), Some(Platform::Windows));
        assert_eq!(parse_platform_flag("--macos"), Some(Platform::Macos));
        assert_eq!(parse_platform_flag("--web"), Some(Platform::Web));
        assert_eq!(parse_platform_flag("--aarch64-linux-android"), None);
        assert_eq!(platform_target(Platform::Android), Some(ANDROID_TARGET));
        assert_eq!(platform_target(Platform::Web), Some(WEB_TARGET));
    }

    #[test]
    fn normalizes_extended_windows_paths_for_cxx_compilers() {
        assert_eq!(
            normalize_windows_cxx_path(r"\\?\C:\temp\shim.cpp").as_deref(),
            Some(r"C:\temp\shim.cpp")
        );
        assert_eq!(
            normalize_windows_cxx_path(r"\\?\UNC\server\share\shim.cpp").as_deref(),
            Some(r"\\server\share\shim.cpp")
        );
        assert_eq!(normalize_windows_cxx_path(r"C:\temp\shim.cpp"), None);
        assert_eq!(normalize_windows_cxx_path(r"\\?\pipe\name"), None);
    }

    #[test]
    fn toml_paths_escape_control_characters_with_toml_syntax() {
        assert_eq!(
            toml_basic_string("C:\\Noctivue\\bad\u{0001}"),
            "\"C:\\\\Noctivue\\\\bad\\u0001\""
        );
    }

    #[test]
    fn package_gate_argument_scan_skips_values_of_other_options() {
        let output_name = vec![
            "-o".to_string(),
            "--frozen".to_string(),
            "--android-format".to_string(),
            "aab".to_string(),
        ];
        assert!(validate_package_args(&output_name).is_ok());

        let conflicting = vec![
            "--frozen".to_string(),
            "--index".to_string(),
            "registry".to_string(),
        ];
        assert!(validate_package_args(&conflicting)
            .unwrap_err()
            .contains("cannot be combined with --index"));
    }

    #[test]
    fn runtime_collisions_are_rejected_before_delivery() {
        let runtime = crate::package_shims::RuntimeFile {
            source: PathBuf::from("support.dat"),
            name: "app.exe".to_string(),
        };
        assert!(check_runtime_collisions(Path::new("app.exe"), &[runtime]).is_err());
        assert!(check_runtime_collisions(Path::new("app"), &[]).is_ok());
    }

    #[test]
    fn bundled_assets_are_copied_beside_the_executable() {
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let project = std::env::temp_dir().join(format!(
            "noctivue-bundled-assets-test-{}-{id}",
            std::process::id()
        ));
        let asset = project.join("assets").join("images").join("sample.bmp");
        let output_dir = project.join("dist");
        std::fs::create_dir_all(asset.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&output_dir).unwrap();
        std::fs::write(&asset, b"fixture image").unwrap();

        let output = output_dir.join("app.exe");
        let copied = copy_bundled_assets(&project, &output).unwrap();
        assert_eq!(copied, Some(output_dir.join("assets")));
        assert_eq!(
            std::fs::read(output_dir.join("assets").join("images").join("sample.bmp")).unwrap(),
            b"fixture image"
        );

        assert_eq!(
            copy_bundled_assets(&project, &project.join("app.exe")).unwrap(),
            Some(project.join("assets"))
        );
        assert!(project
            .join("assets/app-icons/windows/noctivue.ico")
            .is_file());
        std::fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn default_icons_are_bundled_when_project_has_no_assets_directory() {
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let project = std::env::temp_dir().join(format!(
            "noctivue-default-app-icons-test-{}-{id}",
            std::process::id()
        ));
        let output_dir = project.join("dist");
        std::fs::create_dir_all(&output_dir).unwrap();

        let copied = copy_bundled_assets(&project, &output_dir.join("app.exe")).unwrap();
        assert_eq!(copied, Some(output_dir.join("assets")));
        assert!(output_dir.join("assets/app-icons/noctivue.png").is_file());
        assert!(output_dir
            .join("assets/app-icons/windows/noctivue.ico")
            .is_file());

        std::fs::remove_dir_all(project).unwrap();
    }

    #[test]
    fn generated_build_script_tracks_each_link_object() {
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let staging = std::env::temp_dir().join(format!(
            "noctivue-build-script-test-{}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(staging.join("src")).unwrap();
        let module = staging.join("module.o");
        let cxx = staging.join("shim.o");
        write_shim(
            &staging,
            &module,
            std::slice::from_ref(&cxx),
            &crate::package_shims::NativeShimPlan::default(),
            "noctivue_shim_test",
            false,
            false,
        )
        .unwrap();
        assert!(staging.join("Cargo.lock").is_file());
        let script = std::fs::read_to_string(staging.join("build.rs")).unwrap();
        assert!(script.contains("cargo:rerun-if-changed="));
        assert!(script.contains("module.o"));
        assert!(script.contains("shim.o"));
        let main = std::fs::read_to_string(staging.join("src").join("main.rs")).unwrap();
        for (symbol, _, _) in compiler::backends::cranelift::abi::RUNTIME_IMPORTS.iter() {
            assert!(
                main.contains(&format!(
                    "RuntimeRoot(runtime_native::{symbol} as *const ()),"
                )),
                "missing runtime link root for {symbol}"
            );
        }
        assert!(main.contains(
            "RuntimeRoot(runtime_native::gui_windows::noctivue_gui_wait_message_timeout as *const ()),"
        ));
        assert!(main.contains(
            "RuntimeRoot(runtime_native::gui_native::noctivue_gui_monotonic_time_ms as *const ()),"
        ));
        assert!(main.contains("std::hint::black_box(&ROOT_GUI_RUNTIME);"));
        assert!(main.contains("runtime_native::noctivue_rt_shutdown();"));
        std::fs::remove_dir_all(staging).unwrap();
    }

    #[test]
    fn generated_manifest_enables_skia_gl_when_requested() {
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let staging = std::env::temp_dir().join(format!(
            "noctivue-skia-gl-shim-test-{}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(staging.join("src")).unwrap();
        write_shim(
            &staging,
            &staging.join("module.o"),
            &[],
            &crate::package_shims::NativeShimPlan::default(),
            "noctivue_skia_gl_test",
            false,
            true,
        )
        .unwrap();
        let manifest = std::fs::read_to_string(staging.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("features = [\"skia-gl\"]"));
        std::fs::remove_dir_all(staging).unwrap();
    }

    #[test]
    fn generated_build_script_emits_source_link_libraries() {
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let staging = std::env::temp_dir().join(format!(
            "noctivue-link-library-script-test-{}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(staging.join("src")).unwrap();
        let plan = crate::package_shims::NativeShimPlan {
            libraries: vec!["m".to_string(), "graphics".to_string()],
            ..Default::default()
        };
        write_shim(
            &staging,
            &staging.join("module.o"),
            &[],
            &plan,
            "noctivue_link_library_test",
            false,
            false,
        )
        .unwrap();
        let script = std::fs::read_to_string(staging.join("build.rs")).unwrap();
        assert!(script.contains("cargo:rustc-link-lib={}\", \"m\""));
        assert!(script.contains("cargo:rustc-link-lib={}\", \"graphics\""));
        std::fs::remove_dir_all(staging).unwrap();
    }

    #[test]
    fn generated_android_shim_exports_native_activity_entrypoint() {
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let staging = std::env::temp_dir().join(format!(
            "noctivue-android-shim-test-{}-{id}",
            std::process::id()
        ));
        std::fs::create_dir_all(staging.join("src")).unwrap();
        write_shim(
            &staging,
            &staging.join("module.o"),
            &[],
            &crate::package_shims::NativeShimPlan::default(),
            "noctivue_android_test",
            true,
            false,
        )
        .unwrap();
        let manifest = std::fs::read_to_string(staging.join("Cargo.toml")).unwrap();
        assert!(manifest.contains("crate-type = [\"cdylib\"]"));
        let library = std::fs::read_to_string(staging.join("src").join("lib.rs")).unwrap();
        assert!(library.contains("pub fn android_main("));
        assert!(library.contains("runtime_native::gui_native::set_android_app(app)"));
        std::fs::remove_dir_all(staging).unwrap();
    }

    #[test]
    fn android_apk_output_gets_an_apk_suffix() {
        assert_eq!(
            ensure_android_package_suffix(Path::new("dist/mobile"), "apk"),
            PathBuf::from("dist/mobile.apk")
        );
        assert_eq!(
            ensure_android_package_suffix(Path::new("dist/mobile.APK"), "apk"),
            PathBuf::from("dist/mobile.APK")
        );
        assert_eq!(
            ensure_android_package_suffix(Path::new("dist/mobile.bin"), "apk"),
            PathBuf::from("dist/mobile.apk")
        );
    }

    #[test]
    fn android_aab_output_gets_an_aab_suffix() {
        assert_eq!(
            ensure_android_package_suffix(Path::new("dist/mobile"), "aab"),
            PathBuf::from("dist/mobile.aab")
        );
        assert_eq!(
            ensure_android_package_suffix(Path::new("dist/mobile.AAB"), "aab"),
            PathBuf::from("dist/mobile.AAB")
        );
        assert_eq!(
            ensure_android_package_suffix(Path::new("dist/mobile.apk"), "aab"),
            PathBuf::from("dist/mobile.aab")
        );
    }
}
