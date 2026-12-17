//! `noct analyze` — run the complete compiler frontend and summarize findings.

use compiler::diagnostics::DiagnosticSink;

use crate::cmd_ast::{diag_to_json, json_string};

pub fn run(args: &[String]) -> i32 {
    let mut json = false;
    let mut path = None;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "-h" | "--help" => {
                println!("usage: noct analyze [--json] [file.nv]");
                println!(
                    "Run lexing, parsing, resolution, and type checking; exit 1 if errors are found."
                );
                return 0;
            }
            other if other.starts_with('-') => {
                eprintln!(
                    "noct analyze: unknown option `{other}` (usage: noct analyze [--json] [file.nv])"
                );
                return 1;
            }
            other if path.is_none() => path = Some(other.to_string()),
            _ => {
                eprintln!("noct analyze: expected at most one source file");
                return 1;
            }
        }
    }

    let path = path.unwrap_or_else(|| crate::cmd_run::default_entry_file().to_string());
    let graph = match crate::cmd_run::read_module_graph(&[&path]) {
        Ok(graph) => graph,
        Err(error) => {
            eprintln!("noct analyze: cannot load `{path}`: {error}");
            return 1;
        }
    };
    let (source, _) = graph.joined_source();
    let mut sink = DiagnosticSink::new();
    let tokens = compiler::lexer::lex(&source, &mut sink);
    let program = compiler::parser::parse(&tokens, &mut sink);
    graph.emit_diagnostics(&mut sink);
    if !sink.has_errors() {
        let program = graph.link(program);
        let program = compiler::resolver::resolve(program, &mut sink);
        let _module = compiler::typeck::typecheck(program, &mut sink);
    }

    let errors = sink
        .diagnostics()
        .iter()
        .filter(|diagnostic| diagnostic.severity.as_str() == "error")
        .count();
    let warnings = sink.diagnostics().len() - errors;

    if json {
        emit_json(&path, &sink, errors, warnings);
    } else {
        println!("Analyzed {path}: {errors} error(s), {warnings} warning(s)");
        for diagnostic in sink.diagnostics() {
            let code = diagnostic
                .code
                .as_deref()
                .map(|code| format!("[{code}]"))
                .unwrap_or_default();
            println!(
                "{}{code}: {}",
                diagnostic.severity.as_str(),
                diagnostic.message
            );
        }
    }
    i32::from(errors > 0)
}

fn emit_json(path: &str, sink: &DiagnosticSink, errors: usize, warnings: usize) {
    let diagnostics = sink
        .diagnostics()
        .iter()
        .map(diag_to_json)
        .collect::<Vec<_>>();
    println!(
        "{{\n  \"source_file\": {},\n  \"summary\": {{\"errors\": {errors}, \"warnings\": {warnings}}},\n  \"diagnostics\": [\n{}\n  ]\n}}",
        json_string(path),
        diagnostics
            .iter()
            .enumerate()
            .map(|(index, diagnostic)| format!(
                "    {diagnostic}{}",
                if index + 1 == diagnostics.len() {
                    ""
                } else {
                    ","
                }
            ))
            .collect::<Vec<_>>()
            .join("\n")
    );
}
