//! `noct create` — scaffold a new Noctivue project.
//!
//! Implements the minimal slice of the project-creation spec: one
//! project model (no project types), manifest-driven, deterministic,
//! refusing to touch existing paths. What is NOT built here is exactly
//! what the spec defers: targets/capabilities sections (those systems
//! do not exist — the manifest holds no such keys), platform
//! directories (minimal stays minimal), templates composition,
//! `--force`, and Noctide wiring (which must reuse this same model
//! when it lands).
//!
//! Generated tree (`noct create <name>`, run in an empty directory):
//!
//! ```text
//! <name>/
//! ├── nestpkg.nvpm      (canonical `serialize_manifest` output)
//! ├── .gitignore        (toolchain state, build output, `*.nv.env` secrets)
//! ├── lib/
//! │   └── main.nv       (default project entry point)
//! ├── tests/
//! │   └── main_test.nv  (assert-based smoke discovered by `noct test`)
//! ├── docs/
//! │   └── overview.md
//! ├── assets/
//! │   └── app-icons/    (replaceable source and generated platform variants)
//! └── README.md
//! ```
//!
//! No lockfile is generated (package-manager design: the lock is
//! established by `add`/`build`, never invented empty). No
//! dependencies are added (`add` owns that). The standard library
//! needs no manifest entry (it is not a third-party dependency).
//!
//! The `.gitignore` is part of the scaffold on purpose: `nestpkg.lock`
//! and `vendor/` stay tracked (reproducibility and the offline
//! hatch), while fetched bytes, build output, and `*.nv.env` secrets
//! never should be (ADR-017, DEPLOYMENT.md §§1/4).
//!
//! Usage:
//!   noct create <project-name> [--dir <path>] [--force] [--template ci]

use std::path::PathBuf;

use crate::manifest::{parse_manifest, serialize_manifest, Manifest, Package, SemVer};

// ── entry point ────────────────────────────────────────────────────────────

/// Entry point called from `main.rs`.
pub fn run(args: &[String]) -> i32 {
    let mut dir = PathBuf::from(".");
    let mut force = false;
    let mut template_ci = false;
    let mut name: Option<&str> = None;

    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--dir" {
            i += 1;
            if i >= args.len() {
                eprintln!("error: `--dir` requires a path argument");
                return 1;
            }
            dir = PathBuf::from(&args[i]);
        } else if let Some(p) = a.strip_prefix("--dir=") {
            dir = PathBuf::from(p);
        } else if a == "--force" || a == "-f" {
            force = true;
        } else if a == "--template" {
            i += 1;
            if i >= args.len() {
                eprintln!("error: `--template` requires a template name");
                return 1;
            }
            match args[i].as_str() {
                "ci" => template_ci = true,
                other => {
                    eprintln!("error: unknown create template `{other}`");
                    return 1;
                }
            }
        } else if let Some(template) = a.strip_prefix("--template=") {
            match template {
                "ci" => template_ci = true,
                other => {
                    eprintln!("error: unknown create template `{other}`");
                    return 1;
                }
            }
        } else if a.starts_with('-') {
            eprintln!("error: `noct create` does not recognize flag `{}`", a);
            eprintln!("usage: noct create <project-name> [--dir <path>] [--force] [--template ci]");
            return 1;
        } else {
            if name.is_none() {
                name = Some(a.as_str());
            } else {
                eprintln!("error: unexpected positional argument `{}`", a);
                eprintln!("usage: noct create <project-name> [--dir <path>] [--force]");
                return 1;
            }
        }
        i += 1;
    }

    let name = match name {
        Some(n) => n,
        None => {
            eprintln!("error: missing project name");
            eprintln!("usage: noct create <project-name> [--dir <path>] [--force]");
            return 1;
        }
    };

    // Single authoritative rule (create spec §4 — consumed, not redefined).
    if let Err(message) = crate::manifest::validate_project_name(name) {
        eprintln!("error: invalid project name: {message}");
        return 1;
    }

    let root = dir.join(name);
    if root.exists() {
        if force {
            std::fs::remove_dir_all(&root)
                .map_err(|e| {
                    eprintln!("error: cannot remove existing `{}`: {e}", root.display());
                    1
                })
                .ok();
        } else {
            eprintln!(
                "error: destination `{}` already exists (refusing to touch it; \
                 pass --force to overwrite)",
                root.display()
            );
            return 1;
        }
    }

    match scaffold(name, &root, template_ci) {
        Ok(files) => {
            println!("created  {} ({} files)", root.display(), files);
            println!("run it from the project root: noct run");
            0
        }
        Err(message) => {
            eprintln!("error: {message}");
            1
        }
    }
}

// ── scaffold ───────────────────────────────────────────────────────────────

/// Write the canonical tree. Steps are ordered manifest-first (create
/// spec §8: the manifest is authoritative, the filesystem materializes
/// it) and each failure names its step — a partial tree may remain and
/// the message says where it stopped.
fn scaffold(name: &str, root: &std::path::Path, template_ci: bool) -> Result<usize, String> {
    let manifest = Manifest {
        package: Package {
            name: name.to_string(),
            version: SemVer {
                major: 0,
                minor: 1,
                patch: 0,
            },
            description: Some("Created with `noct create`.".to_string()),
            authors: Vec::new(),
            license: None,
            edition: None,
            integration: None,
        },
        syntax: None,
        dependencies: Vec::new(),
        dev_dependencies: Vec::new(),
    };
    let mut files = vec![
        ("nestpkg.nvpm", serialize_manifest(&manifest)),
        (".gitignore", gitignore_source()),
        ("lib/main.nv", main_source(name)),
        ("tests/main_test.nv", test_source(name)),
        ("docs/overview.md", docs_source(name)),
        ("README.md", readme_source(name)),
    ];
    if template_ci {
        files.push((".github/workflows/ci.yml", ci_workflow_source()));
    }

    let mut dirs = vec!["lib", "tests", "docs"];
    if template_ci {
        dirs.push(".github/workflows");
    }
    for dir in dirs {
        std::fs::create_dir_all(root.join(dir))
            .map_err(|e| format!("cannot create `{}/{dir}`: {e}", root.display()))?;
    }
    let mut count = 0;
    for (rel, content) in files {
        std::fs::write(root.join(rel), content.as_bytes())
            .map_err(|e| format!("cannot write `{}/{rel}`: {e}", root.display()))?;
        count += 1;
    }
    count += crate::app_assets::generate_icon_assets(root, &root.join("assets"))
        .map_err(|error| format!("cannot create default app icons: {error}"))?;
    // Self-check (create spec §26 "Validate Project"): the generated
    // manifest must parse back to itself — a generator that emits
    // unreadable manifests is broken by definition.
    let written = std::fs::read_to_string(root.join("nestpkg.nvpm"))
        .map_err(|e| format!("cannot re-read manifest: {e}"))?;
    let back =
        parse_manifest(&written).map_err(|e| format!("generated manifest does not parse: {e}"))?;
    if back != manifest {
        return Err("generated manifest does not round-trip (generator bug)".to_string());
    }
    Ok(count)
}

// ── source generators ──────────────────────────────────────────────────────

/// Minimal valid entry point: runs under `run`/`build`/`test` today
/// (plain `println`, no stdlib imports needed — the prelude covers it).
///
/// The blank line after the `//!` doc comment is load-bearing: `noct fmt`
/// is normative for canonical style (TOOLCHAIN.md §4) and inserts one, so
/// a template without it makes every freshly created project fail
/// `noct fmt --check` on the very first gate of the second-developer loop.
fn main_source(name: &str) -> String {
    format!(
        "# {name} — created by `noct create`.\nshift main():\n    println(\"Hello from {name}!\")\n"
    )
}

/// Minimal assert-based smoke. Runnable directly via
/// `noct run tests/main_test.nv` or discovered by project-aware
/// `noct test`.
///
/// Two canonical rules are load-bearing here, both because a template
/// that fails `noct fmt --check` breaks the second-developer loop on
/// its first gate: the blank line after the `//!` doc comment, and the
/// `;`-joined body — `noct fmt` owns semicolon placement
/// (DECISIONS.md Issue 5) and renders two sibling statements in a body
/// as one line.
fn test_source(name: &str) -> String {
    format!(
        "# Smoke test for {name} (run: noct run tests/main_test.nv or noct test).\nderive double(x: Int) -> Int:\n    x * 2\n\nshift main():\n    assert(double(21) == 42, \"double works\")\n    println(\"tests ok\")\n"
    )
}

/// The scaffolded `.gitignore`.
///
/// Written on the first commit rather than deferred to a setup step,
/// because getting it wrong is how secrets and vendored bytes reach a
/// remote: ADR-017 committed to shipping this guidance with the env-file
/// feature, and a template the author never has to think about is the
/// only version that reliably exists.
///
/// What is deliberately NOT ignored:
/// - `nestpkg.lock` — the checked-in lockfile is the reproducibility
///   contract (TOOLCHAIN.md §3, DEPLOYMENT.md §1). Ignoring it would
///   silently trade reproducible builds for a cleaner status line.
/// - `vendor/` — the committed offline/air-gapped escape hatch
///   (`noct vendor`), which is meant to be checked in on purpose.
///
/// `.noct/` is toolchain-owned derived state and stays ignored: workspace
/// build artifacts live there, while fetched dependency bytes use the
/// global content store.
fn gitignore_source() -> String {
    let mut out = String::new();
    out.push_str("# Noctivue toolchain state: workspace artifacts and resolver\n");
    out.push_str("# caches. All reproducible from\n");
    out.push_str("# `nestpkg.nvpm` + `nestpkg.lock`; never commit it.\n");
    out.push_str(".noct/\n");
    out.push('\n');
    out.push_str("# Build artifacts: native executables and compiled/IR output\n");
    out.push_str("# (STYLE_GUIDE.md 6.7 — generated, not source).\n");
    out.push_str("*.exe\n");
    out.push_str("*.nvc\n");
    out.push_str("*.nvir\n");
    out.push_str("*.wasm\n");
    out.push('\n');
    out.push_str("# Secrets: `*.nv.env` files hold local credentials. `noct run`\n");
    out.push_str("# auto-loads them (process env always wins), so they belong in\n");
    out.push_str("# your environment or a secret store — never in the repository\n");
    out.push_str("# (ADR-017, DEPLOYMENT.md 4).\n");
    out.push_str("*.nv.env\n");
    out
}

fn docs_source(name: &str) -> String {
    format!("# {name} — overview\n\nShort project documentation lives here.\n")
}

fn readme_source(name: &str) -> String {
    format!(
        "# {name}\n\nCreated with `noct create`.\n\n`assets/app-icons/noctivue.png` is the default application icon source. Replace it with a square PNG to brand this project; `noct build` generates the Android, web, and Windows icon sizes from it.\n\nRun and check it from this directory:\n\n    noct run\n    noct test\n    noct fmt --check lib/main.nv tests/main_test.nv\n    noct lint\n    noct build\n"
    )
}

fn ci_workflow_source() -> String {
    r#"name: ci

on:
  push:
  pull_request:

jobs:
  gates:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Checkout Noctivue toolchain
        uses: actions/checkout@v4
        with:
          repository: visionarysoftworks-sys/noctivue
          ref: main
          path: .noctivue-toolchain
      - uses: dtolnay/rust-toolchain@stable
      - name: Format gate
        run: cargo run --locked --manifest-path .noctivue-toolchain/Cargo.toml -p noct-cli -- fmt --check lib/main.nv tests/main_test.nv
      - name: Lint gate
        run: cargo run --locked --manifest-path .noctivue-toolchain/Cargo.toml -p noct-cli -- lint
      - name: Test package
        run: cargo run --locked --manifest-path .noctivue-toolchain/Cargo.toml -p noct-cli -- test
      - name: Build native application
        run: |
          mkdir -p .noct
          cargo run --locked --manifest-path .noctivue-toolchain/Cargo.toml -p noct-cli -- build --out .noct/ci-smoke
      - name: Run application
        run: cargo run --locked --manifest-path .noctivue-toolchain/Cargo.toml -p noct-cli -- run
"#
    .to_string()
}
