use compiler::diagnostics::DiagnosticSink;
use compiler::{lexer, parser};

fn assert_legacy_error(source: &str, expected: &str) {
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let _ = parser::parse(&tokens, &mut sink);

    assert!(
        sink.diagnostics().iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E0103") && diagnostic.message.contains(expected)
        }),
        "expected migration diagnostic containing {expected:?}; got {:?}",
        sink.diagnostics()
    );
}

#[test]
fn ui_colon_led_updates_are_not_misdiagnosed_as_legacy_declarations() {
    let source = "import @ui\nmodel Counter:\n    value: 0\nsurface CounterView(counter: Counter):\n    button(label: \"Add\"):\n        on tap [&mut counter](_event):\n            counter.value: counter.value + 1\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let _ = parser::parse(&tokens, &mut sink);

    assert!(
        !sink.has_errors(),
        "redesigned UI source should parse cleanly: {:?}",
        sink.diagnostics()
    );
}

#[test]
fn replaced_top_level_declarations_and_visibility_are_rejected() {
    for (source, expected) in [
        ("fn old() -> Int: 1\n", "derive or shift"),
        ("struct Point:\n    x: Int\n", "archetype"),
        ("enum Zone:\n    North\n", "state"),
        ("trait Show:\n    show(self)\n", "contract"),
        ("impl Point:\n    fn show(self): 1\n", "extend"),
        (
            "contract Show:\n    fn show(self: &Self) -> String\n",
            "contract signatures",
        ),
        ("export derive visible() -> Int: 1\n", "public by default"),
        ("extern \"C\" fn read() -> Int\n", "ffi"),
        ("task old():\n    1\n", "async shift"),
        ("#[repr(C)]\narchetype Point:\n    x: Int\n", "layout: C"),
        ("Point:\n    x: Int\n", "explicit declaration keyword"),
    ] {
        assert_legacy_error(source, expected);
    }
}

#[test]
fn replaced_statement_syntax_is_rejected() {
    for (source, expected) in [
        (
            "derive old(value: Int) -> Int:\n    match value:\n        _: value\n",
            "route",
        ),
        ("derive old() -> Int:\n    let value = 1\n    value\n", "inferred binding"),
        (
            "derive old() -> Int:\n    var value: Int = 1\n    value\n",
            "use `<-`",
        ),
        (
            "shift old():\n    var value: Int <- 0\n    value = 1\n    value\n",
            "colon-led update",
        ),
        (
            "shift old():\n    var value: Int <- 0\n    value += 1\n    value\n",
            "colon-led update",
        ),
        (
            "derive old(value: Int) -> Int:\n    if let Some(item) = value:\n        item\n    otherwise:\n        0\n",
            "exhaustive `route`",
        ),
        (
            "derive identity<T>(value: T) -> T: value\n",
            "square brackets",
        ),
        (
            "derive first(values: List<Int>) -> Int: 0\n",
            "square brackets",
        ),
        (
            "derive old(value: Int = 1) -> Int: value\n",
            "parameter default",
        ),
        ("const OLD: Int = 1\n", "use `<-`"),
        ("derive old() -> Int: || 1\n", "backslash closure"),
        (
            "derive outer() -> Int:\n    old(): 1\n    2\n",
            "legacy nested function declaration",
        ),
        (
            "derive outer() -> Int:\n    old:\n        1\n    2\n",
            "legacy bare statement declaration",
        ),
    ] {
        assert_legacy_error(source, expected);
    }
}

#[test]
fn semicolons_require_explicit_brace_blocks() {
    assert_legacy_error(
        "shift main():\n    let first: 1; let second: 2\n",
        "explicit brace block",
    );
    assert_legacy_error(
        "shift main(): let first: 1; let second: 2\n",
        "explicit brace block",
    );

    let source = "shift main(): { let first: 1; let second: 2 }";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let _ = parser::parse(&tokens, &mut sink);
    assert!(
        !sink.has_errors(),
        "braced statements should accept semicolons: {:?}",
        sink.diagnostics()
    );
}
