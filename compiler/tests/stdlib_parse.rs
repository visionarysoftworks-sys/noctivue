//! Every stdlib `.nv` file must parse on its own.
//!
//! The module graph parses each file independently before linking it, so a
//! file that only parses when concatenated is not actually importable. This
//! gate catches stray indentation, half-finished edits and encoding damage
//! in the stdlib before they reach a consumer. It deliberately stops at
//! parsing: stdlib modules are not standalone programs and are not required
//! to resolve or typecheck in isolation.

use std::path::{Path, PathBuf};

use compiler::diagnostics::DiagnosticSink;
use compiler::{lexer, parser};

fn collect_nv(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read stdlib dir") {
        let entry = entry.expect("read stdlib entry");
        let path = entry.path();
        if path.is_dir() {
            collect_nv(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("nv") {
            out.push(path);
        }
    }
}

#[test]
fn every_stdlib_module_parses_standalone() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("compiler crate has a parent")
        .join("stdlib");
    let mut files = Vec::new();
    collect_nv(&root, &mut files);
    files.sort();
    assert!(files.len() > 50, "stdlib fixture walk found too few files");

    let mut failures = Vec::new();
    for path in files {
        let source = std::fs::read_to_string(&path).expect("read stdlib source");
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(&source, &mut sink);
        let _program = parser::parse(&tokens, &mut sink);
        if sink.has_errors() {
            failures.push(format!(
                "{}: {:?}",
                path.strip_prefix(&root).unwrap_or(&path).display(),
                sink.diagnostics()
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "stdlib files that do not parse standalone:\n{}",
        failures.join("\n")
    );
}
