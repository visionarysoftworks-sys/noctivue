//! `noct` — the Noctivue command-line toolchain.
//!
//! Commands (TOOLCHAIN.md §2):
//!
//! | Command               | Phase | Status       |
//! |-----------------------|-------|--------------|
//! | `noct run`            | 1     | stub         |
//! | `noct test`           | 1     | stub         |
//! | `noct ast`            | 1     | stub         |
//! | `noct diagnostics`    | 1     | stub         |
//! | `noct analyze`        | 4     | frontend diagnostics |
//! | `noct build`          | 3     | straight-line only |
//! | `noct create`         | 4     | scaffolding with --dir |
//! | `noct fmt`            | 4     | v1 trivia canonicalizer |
//! | `noct lint`           | 4     | L-001 default-on |
//! | `noct add`            | 4     | path + registry (--index) |
//! | `noct audit`          | 4     | trust rows from lock |
//! | `noct publish`        | 4     | --dry-run only (no registry) |
//! | `noct registry`        | 4     | signed keys/verify/publish |
//! | `noct doc`            | 4     | stdout per file |
//! | `noct vendor`         | 4     | offline copy of the lock closure |
//! | `noct get`            | 4+6a  | fetch the locked closure into the store |
//! | `noct fetch`          | 4+6a  | resolve manifest closure + fetch into the store |
//! | `noct clean`          | 4+6a  | reclaim workspace artifacts; global caches are opt-in |
//! | `noct cxx-shim`       | 7     | generate a C ABI shim from JSON bindings |
//! | `noct convert`        | 4     | report-only preflight and safe expression-function conversion |
//! | `noct outdated`       | 4     | index comparison, informational |
//! | `noct completions`    | 4     | shell stub (commands + files) |

mod advisory;
mod app_assets;
mod artifacts;
mod build_graph;
mod closure;
mod cmd_add;
mod cmd_analyze;
mod cmd_ast;
mod cmd_audit;
mod cmd_build;
mod cmd_check;
mod cmd_clean;
mod cmd_completions;
mod cmd_convert;
mod cmd_create;
mod cmd_cxx_shim;
mod cmd_diagnostics;
mod cmd_doc;
mod cmd_fetch;
mod cmd_fmt;
mod cmd_get;
mod cmd_lint;
mod cmd_outdated;
mod cmd_publish;
mod cmd_registry;
mod cmd_repl;
mod cmd_run;
mod cmd_run_vm;
mod cmd_test;
mod cmd_vendor;
mod cxx_shim;
mod foreign_runtime;
mod manifest;
mod noctivue_link;
mod package_shims;
mod registry;
mod registry_catalog;
mod registry_config;
mod registry_http;
mod store;
mod ui_engine;
mod wasm_component;
mod workspace;

use std::process;

use compiler::diagnostics::render::{set_cli_box_style, BoxStyle};

fn main() {
    let mut args: Vec<String> = std::env::args().collect();

    // The diagnostic frame style is global: accept the flag before the
    // subcommand and strip it so no command has to learn it. The default is
    // Unicode; `ascii` is for CI logs and terminals without UTF-8.
    let mut i = 1;
    while i < args.len() {
        let value = if let Some(v) = args[i].strip_prefix("--diagnostics-format=") {
            Some(v.to_string())
        } else if args[i] == "--diagnostics-format" && i + 1 < args.len() {
            let v = args[i + 1].clone();
            args.remove(i + 1);
            Some(v)
        } else {
            None
        };
        if let Some(value) = value {
            match value.as_str() {
                "ascii" => set_cli_box_style(BoxStyle::Ascii),
                "unicode" => set_cli_box_style(BoxStyle::Unicode),
                other => {
                    eprintln!("error: unknown diagnostics format `{other}` (expected `unicode` or `ascii`)");
                    process::exit(1);
                }
            }
            args.remove(i);
            continue;
        }
        i += 1;
    }

    let command = args.get(1).map(String::as_str).unwrap_or("");
    if command == "run" || command == "build" {
        let (selection, command_args) = match ui_engine::parse_selector(&args[2..], command) {
            Ok(parsed) => parsed,
            Err(message) => {
                eprintln!("{message}");
                process::exit(1);
            }
        };
        let is_help = command_args
            .iter()
            .any(|arg| arg == "-h" || arg == "--help");
        if selection == ui_engine::Selection::New && !is_help {
            match ui_engine::selection_adapter(selection) {
                Some(ui_engine::NativeAdapter::Win32) => {
                    std::env::set_var("NOCT_UI_ENGINE", "win32-new");
                }
                Some(ui_engine::NativeAdapter::Unsupported) | None => {
                    eprintln!(
                        "noct {command}: the new UI engine has no native adapter for this host; \
                         omit `--ui-engine new` to use the current engine"
                    );
                    process::exit(1);
                }
            }
        }
        args.truncate(2);
        args.extend(command_args);
    }

    let exit_code = match args.get(1).map(String::as_str) {
        Some("run") => {
            workspace::dispatch("run", &args[2..]).unwrap_or_else(|| cmd_run::run(&args[2..]))
        }
        Some("test") => {
            workspace::dispatch("test", &args[2..]).unwrap_or_else(|| cmd_test::run(&args[2..]))
        }
        Some("ast") => cmd_ast::run(&args[2..]),
        Some("analyze") => cmd_analyze::run(&args[2..]),
        Some("diagnostics") => cmd_diagnostics::run(&args[2..]),
        Some("build") => {
            if std::env::var_os("NOCT_BUILD_GRAPH_WORKER").is_some() {
                cmd_build::run(&args[2..])
            } else {
                workspace::dispatch("build", &args[2..])
                    .unwrap_or_else(|| build_graph::run_single(&args[2..]))
            }
        }
        Some("check") => cmd_check::run(&args[2..]),
        Some("convert") => cmd_convert::run(&args[2..]),
        Some("cxx-shim") => cmd_cxx_shim::run(&args[2..]),
        Some("create") => cmd_create::run(&args[2..]),
        Some("fmt") => cmd_fmt::run(&args[2..]),
        Some("lint") => cmd_lint::run(&args[2..]),
        Some("add") => {
            workspace::dispatch("add", &args[2..]).unwrap_or_else(|| cmd_add::run(&args[2..]))
        }
        Some("fetch") => cmd_fetch::run(&args[2..]),
        Some("audit") => cmd_audit::run(&args[2..]),
        Some("publish") => cmd_publish::run(&args[2..]),
        Some("registry") => cmd_registry::run(&args[2..]),
        Some("doc") => cmd_doc::run(&args[2..]),
        Some("vendor") => cmd_vendor::run(&args[2..]),
        Some("get") => cmd_get::run(&args[2..]),
        Some("clean") => cmd_clean::run(&args[2..]),
        Some("outdated") => cmd_outdated::run(&args[2..]),
        Some("completions") => cmd_completions::run(&args[2..]),
        Some("run-vm") => cmd_run_vm::run(&args[2..]),
        Some("repl") => cmd_repl::run(&args[2..]),
        Some("--version") | Some("-V") => {
            println!("noct {}", env!("CARGO_PKG_VERSION"));
            0
        }
        Some("--help") | Some("-h") | None => {
            print_help();
            0
        }
        Some(unknown) => {
            eprintln!("error: unknown command `{unknown}`\n");
            print_help();
            1
        }
    };

    let mut stdout = std::io::stdout();
    if let Err(error) = std::io::Write::flush(&mut stdout) {
        eprintln!("noct: failed to flush stdout: {error}");
        process::exit(1);
    }
    process::exit(exit_code);
}

fn print_help() {
    println!(
        "noct {version} — the Noctivue toolchain

USAGE:
    noct [--diagnostics-format=<unicode|ascii>] <command> [options]

GLOBAL OPTIONS:
    --diagnostics-format  diagnostic box style (default: unicode; ascii for CI)

COMMANDS:
    run          [Phase 1] Run a .nv file (defaults to project lib/main.nv)
    run-vm       [Phase 2] Run via NIR VM (defaults to project lib/main.nv)
    test         [Phase 1] Run the test suite
    ast          [Phase 1] Dump the AST as JSON (noct ast --json)
    analyze      [Phase 4] Run frontend checks and report diagnostics
    diagnostics  [Phase 1] Dump compiler diagnostics as JSON
    build        [Phase 3] Compile to a native binary (--emit-nir: write the .nvir IR dump)
    check        [Phase 6] Validate manifest and lockfile metadata without fetching
    convert      [Phase 4] Report or safely convert pure expression functions
    cxx-shim     [Phase 7] Generate a C-ABI wrapper from a C++ binding JSON file
    create       [Phase 4] Scaffold a new project
    fmt          [Phase 4] Run the official formatter
    lint         [Phase 4] Run the official linter
    add          [Phase 4] Add a dependency
    fetch        [Phase 4] Resolve and fetch the manifest dependency closure
    audit        [Phase 4] Show dependency trust rows
    publish      [Phase 4] Publish to the package registry (dry run)
    registry     [Phase 4] Signed registry operations (keys, verify, publish)
    doc          [Phase 4] Generate documentation
    vendor       [Phase 4] Copy the dependency closure into vendor/
    get          [Phase 4] Fetch the locked closure into the content store
    clean        [Phase 4] Reclaim the content store (and legacy in-tree dirs)
    outdated     [Phase 4] Show newer indexed versions (informational)
    completions  [Phase 4] Print a shell completion stub
    repl         [Phase 7] Persistent interactive evaluation (noct repl; :help inside)

OPTIONS:
    -h, --help     Print this help message
    -V, --version  Print the toolchain version

    Run `noct build --help` for build-specific flags (--release, --frozen,
    --offline, --index, --emit-nir[=<path>]). `noct run` and `noct test`
    take --frozen, --offline and --index too. At a workspace root, build
    and test process all members by default; `--exclude <name>` filters
    members, `--package <name>` selects one, and run requires `--package`.
",
        version = env!("CARGO_PKG_VERSION")
    );
}
