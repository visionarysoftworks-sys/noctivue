//! `noct diagnostics` — dump compiler diagnostics for a `.nv` file as JSON.
//!
//! [Phase 1] AI-native compiler interface (AI_TOOLING.md §2, ADR-011).
//! Runs the full compiler frontend (lex → parse → resolve → typecheck) and
//! emits all diagnostics as structured JSON to stdout.
//!
//! Usage:
//!   noct diagnostics [file.nv]
//!   noct diagnostics --json [file.nv]

use std::path::Path;

use compiler::diagnostics::DiagnosticSink;

use crate::cmd_ast::{diag_to_json, json_string};

/// Entry point called from `main.rs`.
pub fn run(args: &[String]) -> i32 {
    // Strip --json flag (it's the default / only output format for now)
    let path = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .map(|s| s.as_str())
        .unwrap_or_else(|| crate::cmd_run::default_entry_file());

    // `read_module_graph`, not `ModuleGraph::load`: this command must
    // resolve imports exactly the way `noct run` does, including the
    // content store, `vendor/`, and manifest `path:` dependencies. It
    // used to call `load` directly, so any project with a declared
    // dependency reported `E0101 cannot resolve imported module` here
    // while `noct run` on the same file was perfectly happy — a
    // diagnostic that contradicts the build it is supposed to explain.
    let graph = match crate::cmd_run::read_module_graph(&[path]) {
        Ok(graph) => graph,
        Err(e) => {
            eprintln!("error: cannot load `{path}`: {e}");
            return 1;
        }
    };
    let (source, _) = graph.joined_source();

    let mut sink = DiagnosticSink::new();

    // Full pipeline: lex → parse → resolve → typecheck
    let tokens = compiler::lexer::lex(&source, &mut sink);
    let program = compiler::parser::parse(&tokens, &mut sink);
    graph.emit_diagnostics(&mut sink);
    if !sink.has_errors() {
        let program = graph.link(program);
        let program = compiler::resolver::resolve(program, &mut sink);
        let _module = compiler::typeck::typecheck(program, &mut sink);
    }

    // Emit JSON
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!("  \"source_file\": {},\n", json_string(path)));
    out.push_str("  \"diagnostics\": [\n");

    let diags: Vec<String> = sink.diagnostics().iter().map(diag_to_json).collect();
    for (i, dj) in diags.iter().enumerate() {
        out.push_str(dj);
        if i + 1 < diags.len() {
            out.push(',');
        }
        out.push('\n');
    }

    out.push_str("  ]\n");
    out.push('}');

    println!("{out}");
    0
}
