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
//! no staging dir, no codegen, no cargo. The bare flag writes
//! `<entry-stem>.nvir` beside the entry file; `=<path>` writes exactly
//! there. There is deliberately no stdout form: a dump that scrolls past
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
//! <staging>/src/main.rs  <- extern `noctivue_main`; exit(code)
//! <staging>/build.rs     <- cargo:rustc-link-arg=<staging>/module.obj
//! ```
//!
//! The shim's `main` calls the exported `noctivue_main` (the driver's
//! entry convention: `() -> ()`, exit code always 0 on return — matching
//! the interpreter) and exits. `runtime-native` arrives as a normal rlib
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
use compiler::diagnostics::DiagnosticSink;
use compiler::{lexer, parser, resolver, typeck};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Cargo target cache shared across ALL `noct build` invocations on this
/// machine: `<temp>/noctivue-target-cache`. Without this, every build
/// would recompile `runtime-native` from scratch (fresh staging dir =
/// fresh fingerprints). Cargo's target-dir locking serializes concurrent
/// builds safely; stale cache is cargo's own invalidation problem, and
/// cargo is good at it.
fn shared_target_dir() -> PathBuf {
    std::env::temp_dir().join("noctivue-target-cache")
}

/// Absolute path to the `runtime-native` crate source, baked at compile
/// time from this crate's manifest location. `canonicalize` normalizes the
/// `..` for the generated TOML (a literal `../` inside the temp crate's
/// manifest would resolve against the TEMP dir, not here — the classic
/// mistake; absolutize at the source).
fn runtime_native_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("runtime-native");
    match dir.canonicalize() {
        Ok(abs) => abs,
        Err(_) => dir,
    }
}

fn usage() {
    eprintln!("usage: noct build [file.nv...] [-o <out.exe>] [--backend <auto|cranelift|llvm|wasm>] [--intent <name>] [--release] [--frozen] [--offline] [--index <dir>] [--emit-nir[=<path>]] [--emit-object[=<path>] [--target <triple>] [--freestanding]] [--emit-wasm[=<path>] [--target wasm32-unknown-unknown]]");
    eprintln!("  multiple files concatenate in order, entry point last (tank libraries first)");
    eprintln!(
        "  --frozen: fail if nestpkg.lock is missing or stale (reproducible builds; metadata-only)"
    );
    eprintln!("  --offline: never fetch; a dependency missing from the store is an error");
    eprintln!("  --index <dir>: fetch a locked dependency missing from the store while building");
    eprintln!(
        "  --backend <name>: select codegen (default: auto; explicit backends never fall back)"
    );
    eprintln!("  --intent <name>: development, short-lived, performance, compute, production, low-latency, benchmark-selected, profile-guided, or jit");
    eprintln!("  --explain-backend: print the planner's backend choice and reason");
    eprintln!("  --emit-nir[=<path>]: write the NIR text dump (.nvir) and stop (no codegen/link)");
    eprintln!("  --emit-object[=<path>]: write a native object and stop (no runtime link)");
    eprintln!("  --freestanding: bare-metal object only (requires x86_64-unknown-none)");
    eprintln!("  --target <triple>: select the native object or WASM target");
    eprintln!("  --emit-wasm[=<path>]: emit a WebAssembly module (selects the WASM backend)");
}

/// Default dump location for a bare `--emit-nir`: the entry file's stem
/// **beside the entry file**, not in the CWD — `noct build --emit-nir
/// lib/main.nv` must not scatter `main.nvir` into wherever the user
/// happened to run from. `files` is what the module graph actually read
/// (path + line offset); we prefer it over argv order because an argv
/// path that resolved through a directory module has no useful stem.
fn default_nir_path(files: &[(String, usize)]) -> PathBuf {
    let last = files.last().map(|(p, _)| p.as_str()).unwrap_or("module.nv");
    let path = Path::new(last);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "module".to_string());
    let mut out = path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    out.push(format!("{stem}.nvir"));
    out
}

fn default_object_path(files: &[(String, usize)], target: Option<&str>) -> PathBuf {
    let last = files
        .last()
        .map(|(path, _)| path.as_str())
        .unwrap_or("module.nv");
    let path = Path::new(last);
    let stem = path
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "module".to_string());
    let extension = if cfg!(windows) || target.is_some_and(|triple| triple.contains("windows")) {
        "obj"
    } else {
        "o"
    };
    let mut output = path
        .parent()
        .map(|parent| parent.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    output.push(format!("{stem}.{extension}"));
    output
}

fn default_wasm_path(files: &[(String, usize)]) -> PathBuf {
    let last = files
        .last()
        .map(|(path, _)| path.as_str())
        .unwrap_or("module.nv");
    let path = Path::new(last);
    let stem = path
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "module".to_string());
    let mut output = path
        .parent()
        .map(|parent| parent.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."));
    output.push(format!("{stem}.wasm"));
    output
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

fn check_frozen() -> Result<(), String> {
    // Reproducible-build gate for `--frozen`: the lock is the build
    // input — a missing or stale lock errors (prompting `add`), never
    // silently re-resolves. Skips when no manifest is present
    // (single-file use has no package context) and when the manifest
    // declares no dependencies (nothing to freeze). Pure
    // manifest-vs-lock check only (no cache I/O): cache staleness is
    // `require_package_current`'s job, not `--frozen`'s.
    let workspace_context = crate::workspace::package_context(Path::new("."), None)?;
    let (manifest, lock_path) = match workspace_context {
        Some(context) => context,
        None => {
            let manifest_text = match std::fs::read_to_string("nestpkg.nvpm") {
                Ok(t) => t,
                Err(_) => return Ok(()),
            };
            let manifest = crate::manifest::parse_manifest(&manifest_text)
                .map_err(|e| format!("--frozen: invalid manifest: {e}"))?;
            (manifest, PathBuf::from("nestpkg.lock"))
        }
    };
    let needs_lock = !manifest.dependencies.is_empty() || !manifest.dev_dependencies.is_empty();
    let lock_text = match std::fs::read_to_string(&lock_path) {
        Ok(t) => t,
        Err(_) => {
            if needs_lock {
                return Err(format!(
                    "--frozen: lockfile missing ({} not found; run `noct add` to establish it)",
                    lock_path.display()
                )
                .to_string());
            }
            return Ok(());
        }
    };
    let lock = crate::manifest::parse_lockfile(&lock_text)
        .map_err(|e| format!("--frozen: invalid lockfile: {e}"))?;
    match crate::manifest::verify_frozen(&manifest, &lock) {
        Ok(()) => Ok(()),
        Err(problems) => {
            let mut msg = String::from("--frozen: package is not current:");
            for p in problems {
                msg.push_str(&format!("\n  - {p}"));
            }
            msg.push_str("\n(run `noct add` to refresh)");
            Err(msg)
        }
    }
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
    let mut emit_wasm: Option<Option<String>> = None;
    let mut freestanding = false;
    let mut target: Option<String> = None;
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
    if emit_object.is_some() && emit_wasm.is_some() {
        eprintln!("noct build: --emit-object and --emit-wasm cannot be combined");
        return 1;
    }
    if (emit_object.is_some() || emit_wasm.is_some()) && out.is_some() {
        eprintln!("noct build: use the artifact emission flag's path instead of -o");
        return 1;
    }
    if target.is_some() && emit_object.is_none() && emit_wasm.is_none() {
        eprintln!("noct build: --target requires --emit-object or --emit-wasm");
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
    // The package gate. `--frozen` is metadata-only by contract, so it
    // runs the lock check and stops; otherwise the store is checked,
    // every tree is verified, and `--index` may fill a miss.
    let gate = crate::registry::Gate {
        frozen,
        offline,
        index,
    };
    let gate_result = if frozen {
        check_frozen()
    } else {
        crate::registry::require_package_current(Path::new("."), &gate)
    };
    if let Err(message) = gate_result {
        eprintln!("noct build: {message}");
        return 1;
    }

    // ── 1. Frontend → NIR (same front door as `run-vm`) ────────────────
    // Multi-file like `run`/`run-vm`: libraries first, entry last.
    let graph = match crate::cmd_run::read_module_graph(&inputs) {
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
    let program = graph.link(program);
    let program = resolver::resolve(program, &mut sink);
    let module = typeck::typecheck(program, &mut sink);
    if sink.has_errors() {
        crate::cmd_run::print_diagnostics_multi(&files, &sink);
        return 1;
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
    if let Some(target) = emit_nir {
        let out_path = match target {
            Some(explicit) => PathBuf::from(explicit),
            None => default_nir_path(&files),
        };
        let meta = compiler::nir::NirText {
            package: manifest_package(),
            imports: files.iter().map(|(path, _)| path.clone()).collect(),
        };
        match compiler::nir::to_nir_text(&nir_module, &meta) {
            Ok(text) => match std::fs::write(&out_path, text.as_bytes()) {
                Ok(()) => {
                    println!("wrote {}", out_path.display());
                    return 0;
                }
                Err(e) => {
                    eprintln!("noct build: cannot write `{}`: {e}", out_path.display());
                    return 1;
                }
            },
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
        let output_path = output
            .map(PathBuf::from)
            .unwrap_or_else(|| default_object_path(&files, target.as_deref()));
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
        } else {
            match backends::compile(plan.backend, &nir_module, &options) {
                Ok(artifact) => artifact,
                Err(error) => {
                    eprintln!("noct build: object emission failed: {error}");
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
        if let Err(error) = std::fs::write(&output_path, artifact.bytes) {
            eprintln!(
                "noct build: cannot write object {}: {error}",
                output_path.display()
            );
            return 1;
        }
        return 0;
    }

    if let Some(output) = emit_wasm {
        let output_path = output
            .map(PathBuf::from)
            .unwrap_or_else(|| default_wasm_path(&files));
        let artifact = match backends::compile(plan.backend, &nir_module, &options) {
            Ok(artifact) => artifact,
            Err(error) => {
                eprintln!("noct build: WASM emission failed: {error}");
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

    // ── 2. Staging dir + object emission ───────────────────────────────
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let staging = std::env::temp_dir().join(format!("noctivue-build-{}-{id}", std::process::id()));
    if let Err(e) = std::fs::create_dir_all(staging.join("src")) {
        eprintln!(
            "noct build: cannot create staging dir {}: {e}",
            staging.display()
        );
        return 1;
    }
    // `.obj`, not `.o`: the bytes are COFF either way, but link.exe (via
    // rustc-link-arg) treats `.obj` as an object input unconditionally,
    // while `.o` relies on content sniffing.
    let obj_path = staging.join("module.obj");
    let artifact = match backends::compile(plan.backend, &nir_module, &options) {
        Ok(artifact) => artifact,
        Err(e) => {
            eprintln!("noct build: codegen failed: {e}");
            let _ = std::fs::remove_dir_all(&staging);
            return 1;
        }
    };
    if artifact.format != ArtifactFormat::NativeObject {
        eprintln!(
            "noct build: {} returned a non-object artifact",
            plan.backend.as_str()
        );
        let _ = std::fs::remove_dir_all(&staging);
        return 1;
    }
    if let Err(e) = std::fs::write(&obj_path, artifact.bytes) {
        eprintln!("noct build: cannot write native object: {e}");
        let _ = std::fs::remove_dir_all(&staging);
        return 1;
    }

    // ── 3. Shim crate generation ───────────────────────────────────────
    if let Err(e) = write_shim(&staging, &obj_path) {
        eprintln!("noct build: cannot write shim crate: {e}");
        let _ = std::fs::remove_dir_all(&staging);
        return 1;
    }

    // ── 4. Cargo link ──────────────────────────────────────────────────
    // Stdio inherited: a first-time `runtime-native` compile takes a
    // while, and live cargo progress beats a hung-looking silence.
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let profile: &[&str] = if release { &["--release"] } else { &[] };
    let status = std::process::Command::new(&cargo)
        .arg("build")
        .arg("--quiet")
        .args(profile)
        .current_dir(&staging)
        .env("CARGO_TARGET_DIR", shared_target_dir())
        .env("CARGO_TERM_COLOR", "never")
        .status();
    match status {
        Ok(s) if s.success() => {}
        Ok(s) => {
            eprintln!(
                "noct build: cargo link failed (exit {s}) — staging kept at {}",
                staging.display()
            );
            return 1;
        }
        Err(e) => {
            eprintln!("noct build: cannot run `{cargo} build`: {e} (is cargo on PATH?)");
            return 1;
        }
    }

    // ── 5. Deliver the binary ──────────────────────────────────────────
    let built_exe = shared_target_dir()
        .join(if release { "release" } else { "debug" })
        .join(format!("noctivue_shim{}", std::env::consts::EXE_SUFFIX));
    let out_path = match out {
        // Mirror rustc: `-o foo` on Windows means `foo.exe`.
        Some(o) => ensure_exe_suffix(&PathBuf::from(o)),
        None => {
            // Default output takes the ENTRY file's stem (multi-file
            // convention: libraries first, entry last — `inputs` is
            // non-empty here, checked above).
            let stem = Path::new(inputs.last().expect("inputs non-empty"))
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "a".to_string());
            PathBuf::from(format!("{stem}{}", std::env::consts::EXE_SUFFIX))
        }
    };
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

    // Staging sources served their purpose; the shared target cache (real
    // build time) lives elsewhere and is intentionally kept.
    let _ = std::fs::remove_dir_all(&staging);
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

fn write_shim(staging: &Path, obj_path: &Path) -> std::io::Result<()> {
    let runtime_dir = runtime_native_dir();
    // TOML needs `\\` on Windows — `to_string_lossy` gives single
    // backslashes, which TOML would read as escapes. Debug-escape the path
    // (`{:?}`) to get valid TOML string syntax on every platform.
    let manifest = format!(
        "[package]\nname = \"noctivue_shim\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nruntime-native = {{ path = {:?} }}\n",
        runtime_dir.to_string_lossy().into_owned()
    );
    let mut f = std::fs::File::create(staging.join("Cargo.toml"))?;
    f.write_all(manifest.as_bytes())?;

    let mut f = std::fs::File::create(staging.join("src").join("main.rs"))?;
    f.write_all(
        b"// GENERATED by `noct build` - do not edit.\n\
          \n\
          // The Cranelift object (linked via build.rs) calls the runtime's\n\
          // extern-C symbols, but the linker only pulls archive members the\n\
          // Rust code references - an unreferenced rlib dependency never\n\
          // reaches the link line (LNK2001 on every rt symbol). This rooted\n\
          // static forces the reference; `#[used]` keeps the linker from\n\
          // collecting it as dead. Any one symbol roots the whole object\n\
          // (single-object rlib), resolving all twelve imports. (A plain\n\
          // `as usize` cast would read better but is illegal in const\n\
          // context; a fn-pointer-typed static is the const-legal form.)\n\
          #[used]\n\
          static ROOT_RUNTIME: unsafe extern \"C\" fn(*const u8) =\n\
              runtime_native::noctivue_rt_print;\n\
          // Calls the exported `noctivue_main` (driver entry convention:\n\
          // `() -> ()`, matching the interpreter's ignore-the-return rule)\n\
          // and exits 0 on return. Traps never return: the runtime prints\n\
          // and exits nonzero itself.\n\
          extern \"C\" {\n    fn noctivue_main();\n}\n\
          fn main() {\n    unsafe { noctivue_main() };\n}\n",
    )?;

    // Absolute object path: the build script runs with CWD = staging, but
    // absolutize anyway — relative link-args break the moment cargo wraps
    // the invocation. The `{{}}` renders a literal `{}` into the GENERATED
    // build.rs (NOT `{:?}`: cargo passes `rustc-link-arg` values to the
    // linker verbatim, so quotes from `{:?}` would become part of the
    // filename and link.exe would fail with LNK1104 — learned the hard
    // way). The outer `{:?}` still emits the path as a quoted Rust string
    // literal in the generated source, which is correct there.
    let mut f = std::fs::File::create(staging.join("build.rs"))?;
    write!(
        f,
        "fn main() {{\n    println!(\"cargo:rerun-if-changed=build.rs\");\n    println!(\"cargo:rustc-link-arg={{}}\", {:?});\n}}\n",
        obj_path.to_string_lossy().into_owned(),
    )?;
    Ok(())
}
