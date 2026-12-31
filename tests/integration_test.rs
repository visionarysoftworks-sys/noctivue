//! Integration test — Task 1.12
//!
//! Runs a redesigned-language library example through the compiler pipeline:
//!   lex → parse → resolve → typecheck
//!
//! The older dashboard example remains a migration target; its legacy
//! `async` declaration is covered by an explicit diagnostic test below.

use compiler::diagnostics::DiagnosticSink;

/// Path to the integration target, relative to the workspace root.
const EXAMPLE: &str = "examples/showcase/order_desk/lib/pipeline.nv";
const LEGACY_DASHBOARD: &str = "examples/dashboard.nv";

// ── Helper ────────────────────────────────────────────────────────────────────

fn read_example() -> String {
    std::fs::read_to_string(EXAMPLE).unwrap_or_else(|e| panic!("cannot read {EXAMPLE}: {e}"))
}

// ── Test 1: lex produces tokens without errors ────────────────────────────────

#[test]
fn integration_lex_no_errors() {
    let source = read_example();
    let mut sink = DiagnosticSink::new();
    let tokens = compiler::lexer::lex(&source, &mut sink);
    assert!(
        !sink.has_errors(),
        "lex produced errors on {EXAMPLE}: {:?}",
        sink.diagnostics()
    );
    assert!(
        !tokens.is_empty(),
        "lex produced no tokens from {EXAMPLE}"
    );
}

// ── Test 2: parse produces a program with zero parse errors ───────────────────

#[test]
fn integration_parse_zero_errors() {
    let source = read_example();
    let mut sink = DiagnosticSink::new();
    let tokens = compiler::lexer::lex(&source, &mut sink);
    let program = compiler::parser::parse(&tokens, &mut sink);
    assert!(
        !sink.has_errors(),
        "parse produced errors on {EXAMPLE}: {:?}",
        sink.diagnostics()
    );
    assert!(
        !program.items.is_empty(),
        "parse produced an empty item list for {EXAMPLE}"
    );
}

// ── Test 3: name resolution succeeds ─────────────────────────────────────────

#[test]
fn integration_resolve_zero_errors() {
    let source = read_example();
    let mut sink = DiagnosticSink::new();
    let tokens = compiler::lexer::lex(&source, &mut sink);
    let program = compiler::parser::parse(&tokens, &mut sink);
    let _program = compiler::resolver::resolve(program, &mut sink);

    assert!(
        !sink.has_errors(),
        "resolve produced errors on {EXAMPLE}: {:?}",
        sink.diagnostics()
    );
}

// ── Test 4: type checking succeeds ───────────────────────────────────────────

#[test]
fn integration_typecheck_redesigned_library_zero_errors() {
    let source = read_example();
    let mut sink = DiagnosticSink::new();
    let tokens = compiler::lexer::lex(&source, &mut sink);
    let program = compiler::parser::parse(&tokens, &mut sink);
    let program = compiler::resolver::resolve(program, &mut sink);
    let module = compiler::typeck::typecheck(program, &mut sink);

    // The library example exercises archetypes, states, and computations.
    let struct_names: Vec<&str> = module.structs.iter().map(|s| s.name.as_str()).collect();
    assert!(
        struct_names.contains(&"Order"),
        "expected Order archetype in HIR, got: {:?}",
        struct_names
    );
    assert!(
        !sink.has_errors(),
        "typecheck produced errors on {EXAMPLE}: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn legacy_dashboard_reports_obsolete_async_declaration() {
    let source = std::fs::read_to_string(LEGACY_DASHBOARD)
        .unwrap_or_else(|e| panic!("cannot read {LEGACY_DASHBOARD}: {e}"));
    let mut sink = DiagnosticSink::new();
    let tokens = compiler::lexer::lex(&source, &mut sink);
    compiler::parser::parse(&tokens, &mut sink);

    let errors: Vec<_> = sink.diagnostics().iter().filter(|d| d.is_error()).collect();
    assert_eq!(errors.len(), 1, "unexpected dashboard diagnostics: {errors:?}");
    assert_eq!(errors[0].code.as_deref(), Some("E0100"));
    assert!(
        errors[0]
            .message
            .contains("`async` may only prefix a `shift` declaration"),
        "unexpected legacy-syntax diagnostic: {}",
        errors[0].message
    );
}
