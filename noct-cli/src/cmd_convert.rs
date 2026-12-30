//! Report-only preflight for legacy Noctivue source conversion.

use compiler::ast::Item;
use compiler::diagnostics::DiagnosticSink;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub fn run(args: &[String]) -> i32 {
    let mut report_only = false;
    let mut paths = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--report" => report_only = true,
            "-h" | "--help" => {
                print_help();
                return 0;
            }
            value if value.starts_with('-') => {
                eprintln!("noct convert: unknown option `{value}`");
                print_help();
                return 2;
            }
            path => paths.push(path),
        }
    }

    if !report_only {
        eprintln!(
            "noct convert: source rewriting is not implemented; use `--report` for a \
             non-mutating parser preflight"
        );
        print_help();
        return 2;
    }
    if paths.is_empty() {
        eprintln!("noct convert --report: provide one or more .nv files");
        print_help();
        return 2;
    }

    let mut files = Vec::with_capacity(paths.len());
    let mut parsed = 0usize;
    let mut parse_errors = 0usize;

    for path in paths {
        let source_path = Path::new(path);
        if source_path
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("nv")
        {
            eprintln!("noct convert --report: `{path}` is not a .nv file");
            return 2;
        }

        let source = match fs::read_to_string(source_path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("noct convert --report: cannot read `{path}`: {error}");
                return 1;
            }
        };

        let mut sink = DiagnosticSink::new();
        let tokens = compiler::lexer::lex(&source, &mut sink);
        let program = compiler::parser::parse(&tokens, &mut sink);
        let diagnostics = sink.diagnostics();
        let file_errors = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity.as_str() == "error")
            .count();

        let mut item_counts = BTreeMap::new();
        for item in &program.items {
            count_item(item, &mut item_counts);
        }

        let status = if file_errors == 0 {
            parsed += 1;
            "report_only_review_required"
        } else {
            parse_errors += 1;
            "report_only_parse_error"
        };
        let diagnostic_values: Vec<Value> = diagnostics
            .iter()
            .map(|diagnostic| {
                serde_json::from_str(&crate::cmd_ast::diag_to_json(diagnostic))
                    .expect("compiler diagnostic JSON is valid")
            })
            .collect();
        let item_counts: Map<String, Value> = item_counts
            .into_iter()
            .map(|(kind, count)| (kind, json!(count)))
            .collect();

        files.push(json!({
            "path": path,
            "status": status,
            "top_level_item_counts": item_counts,
            "import_count": program.imports.len(),
            "parse_error_count": file_errors,
            "diagnostics": diagnostic_values,
        }));
    }

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "mode": "report_only",
            "conversion_applied": false,
            "source_changes": 0,
            "summary": {
                "files": files.len(),
                "parsed": parsed,
                "parse_error_files": parse_errors,
                "manual_review": parsed,
                "automatic_conversions": 0,
            },
            "files": files,
        }))
        .expect("converter report serializes")
    );

    if parse_errors == 0 {
        0
    } else {
        1
    }
}

fn count_item(item: &Item, counts: &mut BTreeMap<String, usize>) {
    match item {
        Item::Export(inner) => {
            increment(counts, "export_wrapper");
            count_item(inner, counts);
        }
        Item::Public(inner) => {
            increment(counts, "public_wrapper");
            count_item(inner, counts);
        }
        Item::Private(inner) => {
            increment(counts, "private_wrapper");
            count_item(inner, counts);
        }
        Item::BareDecl(_) => increment(counts, "bare_declaration"),
        Item::UiModel(_) => increment(counts, "ui_model"),
        Item::UiPulse(_) => increment(counts, "ui_pulse"),
        Item::UiSurface(_) => increment(counts, "ui_surface"),
        Item::UiBind(_) => increment(counts, "ui_bind"),
        Item::Function(_) => increment(counts, "function"),
        Item::Task(_) => increment(counts, "task"),
        Item::Struct(_) => increment(counts, "struct"),
        Item::Enum(_) => increment(counts, "enum"),
        Item::Trait(_) => increment(counts, "trait"),
        Item::Impl(_) => increment(counts, "impl"),
        Item::Alias(_) => increment(counts, "alias"),
        Item::Derive(_) => increment(counts, "derive"),
        Item::Const(_) => increment(counts, "const"),
        Item::Static(_) => increment(counts, "static"),
        Item::Mod(_) => increment(counts, "module"),
        Item::ReExport(_) => increment(counts, "re_export"),
        Item::ExportAll(_) => increment(counts, "export_all"),
        Item::ExportAllExcept(_) => increment(counts, "export_all_except"),
    }
}

fn increment(counts: &mut BTreeMap<String, usize>, kind: &str) {
    *counts.entry(kind.to_string()).or_default() += 1;
}

fn print_help() {
    eprintln!(
        "usage: noct convert --report <file.nv> [file.nv ...]\n\
         Reports parser diagnostics and top-level AST item counts without changing sources.\n\
         Automatic source conversion is not implemented yet."
    );
}
