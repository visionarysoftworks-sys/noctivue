//! Phase 6/M5 gate for the observability + resilience stdlib surfaces.
//!
//! The new modules are pure `.nv` values, so they are checked the same way
//! the M4 stdlib is checked: concatenate them with their foundation, run
//! the full frontend, then execute a self-verifying smoke main.

use compiler::diagnostics::DiagnosticSink;

const FOUNDATION: &[&str] = &[
    "stdlib/core/convert.nv",
    "stdlib/core/compare.nv",
    "stdlib/option/option.nv",
    "stdlib/result/result.nv",
    "stdlib/math/constants.nv",
    "stdlib/math/basic.nv",
    "stdlib/testing/assertions.nv",
];

const M5_FILES: &[&str] = &[
    "stdlib/observability/correlation.nv",
    "stdlib/observability/metrics.nv",
    "stdlib/observability/tracing.nv",
    "stdlib/resilience/retry.nv",
    "stdlib/resilience/circuit_breaker.nv",
    "stdlib/resilience/shutdown.nv",
];

fn error_texts(sink: &DiagnosticSink) -> Vec<String> {
    sink.diagnostics()
        .iter()
        .filter(|d| d.is_error())
        .map(|d| format!("{:?}", d))
        .collect()
}

#[test]
fn m5_observability_and_resilience_surfaces_run() {
    let mut sources: Vec<String> = FOUNDATION
        .iter()
        .chain(M5_FILES.iter())
        .chain(std::iter::once(&"tests/fixtures/m5_smoke.nv"))
        .map(|p| std::fs::read_to_string(p).unwrap_or_else(|e| panic!("cannot read {p}: {e}")))
        .collect();
    let mut joined = sources.join("\n");
    if !joined.ends_with('\n') {
        joined.push('\n');
    }
    sources.clear();
    sources.push(joined);

    let mut sink = DiagnosticSink::new();
    let tokens = compiler::lexer::lex(&sources[0], &mut sink);
    let program = compiler::parser::parse(&tokens, &mut sink);
    let program = compiler::resolver::resolve(program, &mut sink);
    let module = compiler::typeck::typecheck(program, &mut sink);
    let errors = error_texts(&sink);
    assert!(
        errors.is_empty(),
        "M5 stdlib failed the frontend:\n  {}",
        errors.join("\n  ")
    );

    let mut interp = interp::Interpreter::new();
    let exit = interp.run(&module, &mut sink);
    let errors = error_texts(&sink);
    assert!(
        exit == 0,
        "M5 smoke exited {exit}:\n  {}",
        errors.join("\n  ")
    );
}
