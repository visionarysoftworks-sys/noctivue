//! Stdlib foundation tests — Task: Phase 4 stdlib track.
//!
//! Covers `stdlib/` per `stdlib/SPEC.md` §7 (gates 1–2):
//!   1. Every foundation file lexes/parses/resolves/typechecks with zero
//!      error diagnostics.
//!   2. Every reserved file parses with zero items (header comments only)
//!      and zero error diagnostics — locks the `reserved` state.
//!   3. Both smoke mains run concatenated with the foundation (SPEC.md
//!      §5.1 order) and exit 0. The smokes are self-verifying: every
//!      expectation is an `assert_*`, so exit 0 proves all values.
//!
//! Golden transcripts (`tests/golden/stdlib/*.stdout`) are compared via
//! the CLI (`noct run <foundation files> <smoke>`) per SPEC.md §7 — the
//! interpreter writes directly to process stdout, so byte comparison
//! lives outside this in-process harness. The differential gate
//! (`run` vs `run-vm`) is recorded blocked in SPEC.md §10: the VM
//! rejects `to_int`/`to_float` builtins, fn-refs-as-values, and
//! multi-file units independent of stdlib code.

use compiler::diagnostics::DiagnosticSink;

// ── File lists (SPEC.md §5.1 order + §9 reserved set) ────────────────────────

/// Runnable foundation modules, in canonical concatenation order.
const FOUNDATION: &[&str] = &[
    "stdlib/core/convert.nv",
    "stdlib/core/compare.nv",
    "stdlib/option/option.nv",
    "stdlib/result/result.nv",
    "stdlib/math/constants.nv",
    "stdlib/math/basic.nv",
    "stdlib/collections/list.nv",
    "stdlib/collections/iterator.nv",
    "stdlib/time/duration.nv",
    "stdlib/strings/string.nv",
    "stdlib/strings/format.nv",
    "stdlib/testing/assertions.nv",
    "stdlib/concurrency/task.nv",
];

/// Reserved (header-only) files. Each must parse to zero items.
const RESERVED: &[&str] = &[
    "stdlib/core/prelude.nv",
    "stdlib/core/types.nv",
    "stdlib/collections/map.nv",
    "stdlib/collections/set.nv",
    "stdlib/collections/stack.nv",
    "stdlib/collections/queue.nv",
    "stdlib/strings/builder.nv",
    "stdlib/strings/unicode.nv",
    "stdlib/testing/test.nv",
    "stdlib/testing/property.nv",
    "stdlib/testing/mock.nv",
];

/// (Smoke main, display name) pairs.
const SMOKES: &[(&str, &str)] = &[
    ("tests/fixtures/stdlib/smoke_core.nv", "smoke_core"),
    (
        "tests/fixtures/stdlib/smoke_lists_strings.nv",
        "smoke_lists_strings",
    ),
];

/// Phase-5 path/file/io/error/env surface (all runnable, no syscalls
/// beyond the local filesystem).
const M4_FILES: &[&str] = &[
    "stdlib/core/convert.nv",
    "stdlib/core/compare.nv",
    "stdlib/option/option.nv",
    "stdlib/result/result.nv",
    "stdlib/strings/string.nv",
    "stdlib/strings/format.nv",
    "stdlib/testing/assertions.nv",
    "stdlib/fs/path.nv",
    "stdlib/fs/file.nv",
    "stdlib/io/stdout.nv",
    "stdlib/error/types.nv",
    "stdlib/env/variables.nv",
    "stdlib/env/config.nv",
    "stdlib/env/dotenv.nv",
];

/// Phase-5 JSON metadata surface.
const JSON_FILES: &[&str] = &[
    "stdlib/core/convert.nv",
    "stdlib/core/compare.nv",
    "stdlib/option/option.nv",
    "stdlib/result/result.nv",
    "stdlib/strings/string.nv",
    "stdlib/strings/format.nv",
    "stdlib/testing/assertions.nv",
    "stdlib/encoding/json/value.nv",
    "stdlib/encoding/json/parser.nv",
    "stdlib/encoding/json/writer.nv",
];

/// Phase-5 process + file-watch surface.
const PROCESS_FILES: &[&str] = &[
    "stdlib/core/convert.nv",
    "stdlib/core/compare.nv",
    "stdlib/option/option.nv",
    "stdlib/result/result.nv",
    "stdlib/strings/string.nv",
    "stdlib/strings/format.nv",
    "stdlib/testing/assertions.nv",
    "stdlib/collections/list.nv",
    "stdlib/process/command.nv",
    "stdlib/process/process.nv",
    "stdlib/fs/metadata.nv",
    "stdlib/fs/file.nv",
    "stdlib/fs/watch.nv",
];

/// Phase-5 log + SQLite surface (includes the dotenv/config/env
/// helpers the log tests lean on).
const LOG_DB_FILES: &[&str] = &[
    "stdlib/core/convert.nv",
    "stdlib/core/compare.nv",
    "stdlib/option/option.nv",
    "stdlib/result/result.nv",
    "stdlib/strings/string.nv",
    "stdlib/strings/format.nv",
    "stdlib/testing/assertions.nv",
    "stdlib/collections/list.nv",
    "stdlib/env/variables.nv",
    "stdlib/env/config.nv",
    "stdlib/env/dotenv.nv",
    "stdlib/log/log.nv",
    "stdlib/db/sqlite.nv",
    "stdlib/db/pool.nv",
];

/// Unique scratch path in the OS temp dir (forward slashes: the `.nv`
/// lexer sees the path inside a double-quoted string).
fn tmp(name: &str) -> String {
    std::env::temp_dir()
        .join(format!("noctivue-stdlib-{}-{}", std::process::id(), name))
        .to_string_lossy()
        .replace('\\', "/")
}

/// Run a checked module; fail the test on nonzero exit or error diags.
fn run_ok(module: &compiler::hir::Module, what: &str) {
    let mut sink = DiagnosticSink::new();
    let mut interp = interp::Interpreter::new();
    let exit = interp.run(module, &mut sink);
    let errors = error_texts(&sink);
    assert!(
        exit == 0,
        "[{what}] interpreter exit code {exit} (expected 0):\n  {}",
        errors.join("\n  ")
    );
}

// ── Helpers ─────────────────────────────────────────────────────────────────

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {path}: {e}"))
}

/// Join several sources like `noct run` does (libraries first, entry last).
fn join(sources: &[String]) -> String {
    let mut out = String::new();
    for s in sources {
        out.push_str(s);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

fn error_texts(sink: &DiagnosticSink) -> Vec<String> {
    sink.diagnostics()
        .iter()
        .filter(|d| d.is_error())
        .map(|d| {
            let code = d.code.as_deref().unwrap_or("?");
            let spans = d
                .labels
                .iter()
                .map(|label| format!("{}..{}", label.span.start, label.span.end))
                .collect::<Vec<_>>()
                .join(", ");
            format!("[{code}] {} ({spans})", d.message)
        })
        .collect()
}

/// Full pipeline through typecheck. Returns the HIR module; panics on error.
fn check(source: &str, what: &str) -> compiler::hir::Module {
    let mut sink = DiagnosticSink::new();
    let tokens = compiler::lexer::lex(source, &mut sink);
    let program = compiler::parser::parse(&tokens, &mut sink);
    let program = compiler::resolver::resolve(program, &mut sink);
    let module = compiler::typeck::typecheck(program, &mut sink);
    let errors = error_texts(&sink);
    assert!(
        errors.is_empty(),
        "{what} produced error diagnostics:\n  {}",
        errors.join("\n  ")
    );
    module
}

// ── Gate 1: foundation files are error-free ─────────────────────────────────

#[test]
fn stdlib_foundation_zero_errors() {
    for path in FOUNDATION {
        let source = read(path);
        let mut sink = DiagnosticSink::new();
        let tokens = compiler::lexer::lex(&source, &mut sink);
        assert!(
            !tokens.is_empty(),
            "{path} lexed to zero tokens (reserved files belong in RESERVED)"
        );
        let program = compiler::parser::parse(&tokens, &mut sink);
        assert!(
            !program.items.is_empty(),
            "{path} parsed to zero items (reserved files belong in RESERVED)"
        );
        let program = compiler::resolver::resolve(program, &mut sink);
        let _ = compiler::typeck::typecheck(program, &mut sink);
        let errors = error_texts(&sink);
        assert!(
            errors.is_empty(),
            "{path} produced error diagnostics:\n  {}",
            errors.join("\n  ")
        );
    }
}

// ── Gate 2: reserved files stay header-only ─────────────────────────────────

#[test]
fn stdlib_reserved_zero_items_zero_errors() {
    for path in RESERVED {
        let source = read(path);
        let mut sink = DiagnosticSink::new();
        let tokens = compiler::lexer::lex(&source, &mut sink);
        let program = compiler::parser::parse(&tokens, &mut sink);
        assert!(
            program.items.is_empty(),
            "{path} must stay header-only (zero items); found {} item(s) — \
             promote it to a runnable module with a SPEC.md amendment instead",
            program.items.len()
        );
        let errors = error_texts(&sink);
        assert!(
            errors.is_empty(),
            "{path} produced error diagnostics:\n  {}",
            errors.join("\n  ")
        );
    }
}

// ── Gate 3: smoke mains exit 0 over the concatenated foundation ─────────────

#[test]
fn stdlib_smoke_exit_zero() {
    let libs: Vec<String> = FOUNDATION.iter().map(|p| read(p)).collect();
    for (path, name) in SMOKES {
        let mut sources = libs.clone();
        sources.push(read(path));
        let module = check(&join(&sources), name);
        run_ok(&module, name);
    }
}

#[test]
fn stdlib_source_algorithms_cover_boundaries() {
    let mut sources: Vec<String> = FOUNDATION.iter().map(|p| read(p)).collect();
    sources.push(read("stdlib/strings/push.nv"));
    // This test checks a flat bundle without ModuleGraph import rewriting.
    let mut pop_source = read("stdlib/strings/pop.nv");
    for (qualified, flat) in [
        ("import strings::string as string_api\n", ""),
        ("import strings::format as format_api\n", ""),
        ("string_api.string_len", "string_len"),
        ("format_api.format_char", "format_char"),
    ] {
        pop_source = pop_source.replace(qualified, flat);
    }
    sources.push(pop_source);
    sources.push(
        r#"fn smoke_suffix(s: String) -> String:
    s + "!"
fn smoke_flip(b: Bool) -> Bool:
    b == false
fn smoke_optional_increment(x: Int) -> Option<Int>:
    if x < 0:
        None
    else:
        Some(x + 1)
fn smoke_checked_increment(x: Int) -> Result<Int, String>:
    if x < 0:
        Err("negative")
    else:
        Ok(x + 1)
fn smoke_recover_increment(message: String) -> Result<Int, String>:
    if message == "retry":
        Ok(1)
    else:
        Err(message)
fn smoke_is_even(x: Int) -> Bool:
    x % 2 == 0
fn smoke_annotate_error(message: String) -> String:
    message + "!"
fn main():
    assert_int_eq(string_len("λ🙂a"), 3)
    assert_int_eq(string_len("漢"), 1)
    assert_true(char_eq(option_expect_char(string_char_at("λ🙂a", 1), "unicode index"), '🙂'), "character index")
    match string_char_at("λ🙂a", 3):
        Some(_): assert(false, "character index past end returned Some")
        None: assert(true, "character index past end returned None")
    assert_true(string_starts_with("λ🙂a", "λ"), "unicode prefix")
    assert_true(string_ends_with("λ🙂a", "🙂a"), "unicode suffix")
    assert_true(string_ends_with("a", "ab") == false, "suffix longer")
    assert_int_eq(option_expect(string_index_of("aaaa", "aa"), "first"), 0)
    assert_int_eq(option_expect(string_last_index_of("aaaa", "aa"), "last"), 2)
    assert_int_eq(option_expect(string_index_of("abc", ""), "empty first"), 0)
    assert_int_eq(option_expect(string_last_index_of("abc", ""), "empty last"), 3)
    assert_none(string_index_of("abc", "abcd"))
    assert_none(string_last_index_of("abc", "abcd"))
    assert_true(string_contains("abc", ""), "empty needle")
    assert_true(string_contains("abc", "bc"), "present needle")
    assert_true(string_contains("abc", "bd") == false, "missing needle")
    assert_string_eq(string_push("λ", '🙂'), "λ🙂")
    let popped = string_pop("λ🙂")
    assert_string_eq(popped[0], "λ")
    match popped[1]:
        Some(c): assert_true(char_eq(c, '🙂'), "pop returns last character")
        None: assert(false, "pop returned no character")
    let empty_pop = string_pop("")
    assert_string_eq(empty_pop[0], "")
    match empty_pop[1]:
        Some(_): assert(false, "empty pop returned a character")
        None: assert(true, "")
    assert_int_eq(gcd(0 - 54, 24), 6)
    assert_int_eq(gcd(0 - 54, 0 - 24), 6)
    assert_int_eq(gcd(0, 0), 0)
    assert_int_eq(gcd(42, 0), 42)
    assert_int_eq(lcm(0 - 6, 4), 12)
    assert_int_eq(lcm(0, 7), 0)
    assert_int_eq(pow_int(7, 0), 1)
    assert_int_eq(pow_int(0, 0), 1)
    assert_int_eq(pow_int(2, 10), 1024)
    assert_int_eq(pow_int(2, 30), 1073741824)
    assert_int_eq(pow_int(0 - 2, 3), 0 - 8)
    assert_int_eq(factorial(0), 1)
    assert_int_eq(factorial(1), 1)
    assert_int_eq(fibonacci(10), 55)
    assert_true(is_prime(2), "smallest prime")
    assert_true(is_prime(1) == false, "one is not prime")
    assert_true(is_prime(9) == false, "composite")
    assert_true(is_prime(0 - 11) == false, "negative is not prime")
    let negative_duration = duration_from_millis(0 - 20)
    let positive_duration = duration_from_millis(50)
    assert_int_eq(duration_as_millis(duration_add(negative_duration, positive_duration)), 30)
    assert_int_eq(duration_as_millis(duration_scale(negative_duration, 2)), 0 - 40)
    assert_true(duration_lt(negative_duration, duration_zero()), "negative duration ordering")
    assert_string_eq(int_to_string(0 - 42), "-42")
    assert_string_eq(bool_to_string(false), "false")
    assert_none(string_to_int("not-an-int"))
    assert_true(int_le(3, 3), "int less-or-equal")
    assert_true(int_gt(3, 2), "int greater-than")
    assert_true(int_ge(3, 3), "int greater-or-equal")
    assert_true(float_gt(2.5, 1.5), "float greater-than")
    assert_true(float_ge(2.5, 2.5), "float greater-or-equal")
    assert_true(char_lt('a', 'b'), "char less-than")
    assert_true(char_ge('b', 'b'), "char greater-or-equal")
    assert_int_eq(option_unwrap_or(None, 9), 9)
    assert_none(option_and(Some(1), None))
    assert_none(option_flatten(Some(None)))
    assert_true(option_contains(Some(3), 3), "option contains")
    assert_true(option_contains_string(Some("ok"), "ok"), "string option contains")
    assert_true(option_contains_bool(Some(true), true), "bool option contains")
    assert_string_eq(option_unwrap_or_string(None, "fallback"), "fallback")
    assert_true(option_expect_bool(Some(true), "bool present"), "bool expect")
    assert_string_eq(option_expect_string(Some("present"), "string present"), "present")
    match option_map_string(smoke_suffix, Some("mapped")):
        Some(v): assert_string_eq(v, "mapped!")
        None: assert(false, "string option map failed")
    match option_map_bool(smoke_flip, None):
        Some(_): assert(false, "None option map returned Some")
        None: assert(true, "None option map stayed None")
    match option_and_then_int(smoke_optional_increment, Some(3)):
        Some(v): assert_int_eq(v, 4)
        None: assert(false, "option and-then failed")
    assert_none(option_filter_int(smoke_is_even, Some(3)))
    assert_string_eq(result_unwrap_or_string(Err("bad"), "fallback"), "fallback")
    assert_true(result_unwrap_or_bool(Err("bad"), true), "result bool fallback")
    assert_true(result_is_ok_bool(Ok(false)), "bool result ok")
    assert_true(result_is_err_string(Err("failure")), "string result err")
    assert_string_eq(result_expect_string(Ok("value"), "string result"), "value")
    assert_true(result_expect_bool(Ok(true), "bool result"), "bool result expect")
    match result_map_bool(smoke_flip, Ok(true)):
        Ok(v): assert_true(v == false, "bool result map")
        Err(_): assert(false, "bool result map failed")
    match result_map_err_int(smoke_annotate_error, Err("bad")):
        Ok(_): assert(false, "error map changed Err to Ok")
        Err(e): assert_string_eq(e, "bad!")
    match result_and_then_int(smoke_checked_increment, Ok(4)):
        Ok(v): assert_int_eq(v, 5)
        Err(_): assert(false, "result and-then failed")
    match result_or_else(smoke_recover_increment, Err("retry")):
        Ok(v): assert_int_eq(v, 1)
        Err(_): assert(false, "result recovery failed")
    assert_string_eq(result_unwrap_err_or(Err("reason"), "fallback"), "reason")
    match result_map_int(smoke_identity, Ok(4)):
        Ok(v): assert_int_eq(v, 5)
        Err(_): assert(false, "result map failed")
    assert_int_eq(option_expect(option_map_int(smoke_identity, Some(4)), "mapped"), 5)
"#
        .to_string(),
    );
    sources.push("fn smoke_identity(x: Int) -> Int:\n    x + 1\n".to_string());
    let module = check(&join(&sources), "stdlib_source_algorithms");
    run_ok(&module, "stdlib_source_algorithms");
}

#[test]
fn stdlib_collection_algorithms_cover_boundaries() {
    let mut sources: Vec<String> = FOUNDATION.iter().map(|p| read(p)).collect();
    sources.push(read("stdlib/collections/array.nv"));
    sources.push(read("stdlib/collections/vector.nv"));
    sources.push(
        r#"fn stdlib_test_is_even(x: Int) -> Bool:
    x % 2 == 0
fn stdlib_test_double(x: Int) -> Int:
    x * 2
fn main():
    let values = [4, 1, 4, 2, 9]
    assert_int_eq(list_len(values), 5)
    assert_int_eq(list_sum(values), 20)
    assert_true(list_contains(values, 9), "list finds last value")
    assert_int_eq(option_expect(list_index_of(values, 4), "first duplicate"), 0)
    assert_int_eq(list_count_if(values, stdlib_test_is_even), 3)
    assert_none(list_get(values, 5))
    assert_none(list_get(values, 0 - 1))
    assert_none(list_min([]))
    assert_none(list_max([]))
    assert_int_eq(option_expect(list_binary_search([1, 3, 5, 7], 7), "last binary-search item"), 3)
    assert_none(list_binary_search([1, 3, 5, 7], 4))
    assert_int_eq(array_sum([2, 4, 6]), 12)
    assert_none(array_get([2, 4, 6], 3))
    assert_int_eq(option_expect(array_binary_search([2, 4, 6], 4), "array search"), 1)
    assert_true(array_is_sorted([]), "empty array is sorted")
    assert_int_eq(vec_sum([3, 5, 7]), 15)
    assert_none(vec_get([3], 1))
    assert_int_eq(option_expect(vec_binary_search([1, 2, 3], 1), "vector search"), 0)
    assert_int_eq(list_len(list_push([], 8)), 1)
    assert_int_eq(list_get(list_push([1, 2], 3), 2) ?? 0, 3)
    assert_int_eq(list_len(list_map_int(stdlib_test_double, [])), 0)
    assert_int_eq(list_get(list_map_int(stdlib_test_double, [2, 4]), 1) ?? 0, 8)
    assert_int_eq(list_len(list_filter_int(stdlib_test_is_even, [1, 3])), 0)
    assert_int_eq(list_get(list_filter_int(stdlib_test_is_even, [1, 2, 3, 4]), 1) ?? 0, 4)
"#
        .to_string(),
    );
    let module = check(&join(&sources), "stdlib_collection_boundaries");
    run_ok(&module, "stdlib_collection_boundaries");
}

#[test]
fn stdlib_float_char_option_result_helpers() {
    let libs: Vec<String> = FOUNDATION.iter().map(|p| read(p)).collect();
    let mut sources = libs;
    sources.push(
        r#"fn stdlib_float_step(x: Float) -> Float:
    x + 0.5
fn stdlib_float_option(x: Float) -> Option<Float>:
    Some(x + 1.0)
fn stdlib_positive_float(x: Float) -> Bool:
    x > 0.0
fn stdlib_char_identity(x: Char) -> Char:
    x
fn stdlib_char_option(x: Char) -> Option<Char>:
    Some(x)
fn stdlib_is_x(x: Char) -> Bool:
    x == 'x'
fn stdlib_float_result(x: Float) -> Result<Float, String>:
    if x < 0.0:
        Err("negative")
    else:
        Ok(x + 0.5)
fn stdlib_char_result(x: Char) -> Result<Char, String>:
    if x == 'z':
        Err("last")
    else:
        Ok(x)
fn stdlib_annotate_error(message: String) -> String:
    message + "!"
fn stdlib_recover_char(message: String) -> Result<Char, String>:
    if message == "retry":
        Ok('r')
    else:
        Err(message)
fn main():
    assert_true(option_is_some_float(Some(2.5)), "float option present")
    assert_true(option_is_none_char(None), "char option absent")
    assert_true(option_unwrap_or_float(None, 1.25) == 1.25, "float option fallback")
    assert_true(char_eq(option_expect_char(Some('x'), "char present"), 'x'), "char option expect")
    match option_map_float(stdlib_float_step, Some(1.0)):
        Some(v): assert_true(v == 1.5, "float option map")
        None: assert(false, "float option map failed")
    match option_map_char(stdlib_char_identity, Some('x')):
        Some(v): assert_true(char_eq(v, 'x'), "char option map")
        None: assert(false, "char option map failed")
    match option_and_then_float(stdlib_float_option, Some(1.0)):
        Some(v): assert_true(v == 2.0, "float option and-then")
        None: assert(false, "float option and-then failed")
    match option_and_then_char(stdlib_char_option, Some('x')):
        Some(v): assert_true(char_eq(v, 'x'), "char option and-then")
        None: assert(false, "char option and-then failed")
    match option_filter_float(stdlib_positive_float, Some(1.0)):
        Some(_): assert(true, "float option filter")
        None: assert(false, "float option filter failed")
    match option_filter_char(stdlib_is_x, Some('x')):
        Some(_): assert(true, "char option filter")
        None: assert(false, "char option filter failed")
    match option_or_float(None, Some(2.0)):
        Some(v): assert_true(v == 2.0, "float option or")
        None: assert(false, "float option or failed")
    match option_and_char(Some('x'), Some('y')):
        Some(v): assert_true(char_eq(v, 'y'), "char option and")
        None: assert(false, "char option and failed")
    match option_flatten_float(Some(Some(3.0))):
        Some(v): assert_true(v == 3.0, "float option flatten")
        None: assert(false, "float option flatten failed")
    match option_flatten_char(Some(Some('x'))):
        Some(v): assert_true(char_eq(v, 'x'), "char option flatten")
        None: assert(false, "char option flatten failed")
    assert_true(option_contains_float(Some(2.5), 2.5), "float option contains")
    assert_true(option_contains_char(Some('x'), 'x'), "char option contains")
    assert_true(result_is_ok_float(Ok(2.5)), "float result ok")
    assert_true(result_is_err_char(Err("bad")), "char result err")
    assert_true(result_unwrap_or_float(Err("bad"), 2.5) == 2.5, "float result fallback")
    assert_true(char_eq(result_expect_char(Ok('x'), "char result"), 'x'), "char result expect")
    match result_map_float(stdlib_float_step, Ok(1.0)):
        Ok(v): assert_true(v == 1.5, "float result map")
        Err(_): assert(false, "float result map failed")
    match result_map_char(stdlib_char_identity, Ok('x')):
        Ok(v): assert_true(char_eq(v, 'x'), "char result map")
        Err(_): assert(false, "char result map failed")
    match result_map_err_float(stdlib_annotate_error, Err("bad")):
        Ok(_): assert(false, "float error map changed Err to Ok")
        Err(e): assert_string_eq(e, "bad!")
    match result_map_err_char(stdlib_annotate_error, Err("bad")):
        Ok(_): assert(false, "char error map changed Err to Ok")
        Err(e): assert_string_eq(e, "bad!")
    match result_and_then_float(stdlib_float_result, Ok(1.0)):
        Ok(v): assert_true(v == 1.5, "float result and-then")
        Err(_): assert(false, "float result and-then failed")
    match result_and_then_char(stdlib_char_result, Ok('x')):
        Ok(v): assert_true(char_eq(v, 'x'), "char result and-then")
        Err(_): assert(false, "char result and-then failed")
    match result_or_float(Err("bad"), Ok(3.0)):
        Ok(v): assert_true(v == 3.0, "float result or")
        Err(_): assert(false, "float result or failed")
    match result_or_else_char(stdlib_recover_char, Err("retry")):
        Ok(v): assert_true(char_eq(v, 'r'), "char result recovery")
        Err(_): assert(false, "char result recovery failed")
    assert_true(result_contains_float(Ok(2.5), 2.5), "float result contains")
    assert_true(result_contains_char(Ok('x'), 'x'), "char result contains")
    assert_string_eq(result_unwrap_err_or_float(Err("reason"), "fallback"), "reason")
    assert_string_eq(result_unwrap_err_or_char(Err("reason"), "fallback"), "reason")
"#
        .to_string(),
    );
    let module = check(&join(&sources), "stdlib_float_char_option_result");
    run_ok(&module, "stdlib_float_char_option_result");
}

// ── Phase-5 surface tests ───────────────────────────────────────────────────
// Each concatenates its file list with a self-verifying `main`
// (every expectation is an `assert_*`; exit 0 proves all values).

#[test]
fn stdlib_m4_path_and_file_surface_runs() {
    let path = tmp("m4.txt");
    let _ = std::fs::remove_file(&path);
    let libs: Vec<String> = M4_FILES.iter().map(|p| read(p)).collect();
    let mut sources = libs;
    sources.push(format!(
        r#"fn must_write(path: String, contents: String) -> Unit:
    match file_write_text(path, contents):
        Ok(_):
            assert(true, "")
        Err(e):
            assert(false, "write failed")
fn must_read(path: String) -> String:
    var out = ""
    match file_read_text(path):
        Ok(text):
            out = text
        Err(e):
            assert(false, "read failed")
    out
fn main():
    assert_string_eq(path_join("a", "b"), "a/b")
    assert_string_eq(path_join("a/", "b"), "a/b")
    assert_string_eq(path_basename("a/b/c.nv"), "c.nv")
    assert_string_eq(path_dirname("a/b/c.nv"), "a/b")
    assert_string_eq(path_dirname("c.nv"), ".")
    assert_string_eq(path_extension("c.nv"), ".nv")
    assert_true(path_is_absolute("/x"), "rooted")
    assert_true(path_is_absolute("C:/x"), "drive")
    assert_true(path_is_absolute("rel") == false, "relative")
    assert_true(file_exists("{path}") == false, "missing at start")
    must_write("{path}", "hello")
    assert_true(file_exists("{path}"), "written file exists")
    assert_string_eq(must_read("{path}"), "hello")
    let info = error_info("E0", "oops", "fs")
    assert_string_eq(error_info_display(info), "fs: E0: oops")
    let bare = error_info("E1", "bad", "")
    assert_string_eq(error_info_display(bare), "E1: bad")
    let with_ctx = error_info_context(info, "while testing")
    assert_string_eq(with_ctx.code, "E0")
    stdout_write("m4-ok")
"#,
        path = path
    ));
    let module = check(&join(&sources), "m4_path_and_file");
    run_ok(&module, "m4_path_and_file");
    let _ = std::fs::remove_file(&path);
}

#[test]
fn stdlib_m4_errors_and_config_surface_runs() {
    let kv_path = tmp("config.kv");
    let env_path = tmp("cfg.nv.env");
    let _ = std::fs::remove_file(&kv_path);
    let _ = std::fs::remove_file(&env_path);
    std::fs::write(&kv_path, "# comment\nANSWER=42\n").unwrap();
    std::fs::write(&env_path, "T2_LOADED=yes\n").unwrap();
    let libs: Vec<String> = M4_FILES.iter().map(|p| read(p)).collect();
    let mut sources = libs;
    sources.push(format!(
        r#"fn main():
    assert_string_eq(config_or("NOCTIVUE_TEST_ABSENT_XYZ", "dflt"), "dflt")
    match config_require("NOCTIVUE_TEST_ABSENT_XYZ"):
        Ok(_):
            assert(false, "missing require passed")
        Err(e):
            assert_true(string_contains(e, "NOCTIVUE_TEST_ABSENT_XYZ"), "names the variable")
    match config_file("{kv}", "ANSWER"):
        Ok(v):
            assert_string_eq(v, "42")
        Err(e):
            assert(false, "config file read failed")
    match config_file("{kv}", "MISSING"):
        Ok(_):
            assert(false, "missing key passed")
        Err(_):
            assert(true, "")
    match config_env("NOCTIVUE_TEST_ABSENT_XYZ"):
        Some(_):
            assert(false, "absent env present")
        None:
            assert(true, "")
    match dotenv_load("{env}"):
        Ok(n):
            assert_int_eq(n, 1)
        Err(e):
            assert(false, "dotenv load failed")
    assert_string_eq(config_or("T2_LOADED", "no"), "yes")
"#,
        kv = kv_path,
        env = env_path
    ));
    let module = check(&join(&sources), "m4_errors_and_config");
    run_ok(&module, "m4_errors_and_config");
    std::env::remove_var("T2_LOADED");
    let _ = std::fs::remove_file(&kv_path);
    let _ = std::fs::remove_file(&env_path);
}

#[test]
fn stdlib_json_metadata_round_trip_runs() {
    let libs: Vec<String> = JSON_FILES.iter().map(|p| read(p)).collect();
    let mut sources = libs;
    sources.push(
        r#"fn main():
    let obj = json_object_string_pair("name", "Ada", "lang", "nv")
    match json_validate(obj):
        Ok(_):
            assert(true, "")
        Err(e):
            assert(false, "valid object rejected")
    match json_validate("nope \{"):
        Ok(_):
            assert(false, "invalid json passed")
        Err(_):
            assert(true, "")
    match json_parse(obj):
        Ok(_):
            assert(true, "")
        Err(e):
            assert(false, "parse failed")
    match json_parse_string_field(obj, "name"):
        Ok(v):
            assert_string_eq(v, "Ada")
        Err(e):
            assert(false, "field read failed")
    match json_get_string(obj, "lang"):
        Ok(v):
            assert_string_eq(v, "nv")
        Err(e):
            assert(false, "get_string failed")
"#
        .to_string(),
    );
    let module = check(&join(&sources), "json_metadata");
    run_ok(&module, "json_metadata");
}

#[test]
fn stdlib_process_and_watch_surface_runs() {
    let watch_path = tmp("watch.txt");
    let _ = std::fs::remove_file(&watch_path);
    std::fs::write(&watch_path, "v1").unwrap();
    let (program, args) = if cfg!(windows) {
        ("cmd".to_string(), r#"["/c", "echo", "hi"]"#.to_string())
    } else {
        ("echo".to_string(), r#"["hi"]"#.to_string())
    };
    let libs: Vec<String> = PROCESS_FILES.iter().map(|p| read(p)).collect();
    let mut sources = libs;
    sources.push(format!(
        r#"fn main():
    match process_run("{program}", {args}):
        Ok(out):
            assert_true(process_succeeded(out), "echo succeeds")
            assert_true(string_contains(process_stdout(out), "hi"), "echo output")
        Err(e):
            assert(false, "process run failed")
    match process_run("noctivue-test-absent-binary-xyz", []):
        Ok(_):
            assert(false, "absent binary passed")
        Err(_):
            assert(true, "")
    match watch_snapshot("{watch}"):
        Ok(first):
            sleep_builtin(15)
            match file_write_text("{watch}", "v2"):
                Ok(_):
                    assert(true, "")
                Err(e):
                    assert(false, "rewrite failed")
            match watch_changed("{watch}", first):
                Ok(changed):
                    assert_true(changed, "rewrite detected")
                Err(e):
                    assert(false, "changed check failed")
            match watch_snapshot("{watch}"):
                Ok(second):
                    match watch_changed("{watch}", second):
                        Ok(changed):
                            assert_true(changed == false, "no spurious change")
                        Err(e):
                            assert(false, "recheck failed")
                Err(e):
                    assert(false, "resnapshot failed")
        Err(e):
            assert(false, "snapshot failed")
"#,
        program = program,
        args = args,
        watch = watch_path
    ));
    let module = check(&join(&sources), "process_and_watch");
    run_ok(&module, "process_and_watch");
    let _ = std::fs::remove_file(&watch_path);
}

#[test]
fn stdlib_log_db_surface_runs() {
    let db_path = tmp("t5.db");
    let _ = std::fs::remove_file(&db_path);
    let libs: Vec<String> = LOG_DB_FILES.iter().map(|p| read(p)).collect();
    let mut sources = libs;
    sources.push(format!(
        r#"fn seed_users(db: Db) -> Unit:
    match db_exec(db, "CREATE TABLE users(name TEXT, age INT)", "[]"):
        Ok(_):
            assert(true, "")
        Err(e):
            assert(false, "create failed")
    match db_exec(db, "INSERT INTO users(name, age) VALUES ('Alice', 30)", "[]"):
        Ok(n):
            assert_int_eq(n, 1)
        Err(e):
            assert(false, "insert alice failed")
    match db_exec(db, "INSERT INTO users(name, age) VALUES ('Bob', 25)", "[]"):
        Ok(n):
            assert_int_eq(n, 1)
        Err(e):
            assert(false, "insert bob failed")
fn assert_user_rows(db: Db) -> Unit:
    match db_query(db, "SELECT name, age FROM users ORDER BY name", "[]"):
        Ok(rows):
            assert_int_eq(list_len_string(rows), 2)
            match list_first_string(rows):
                Some(first):
                    assert_true(string_contains(first, "Alice"), "alice first")
                None:
                    assert(false, "no rows")
        Err(e):
            assert(false, "query failed")
fn assert_pool(path: String) -> Unit:
    match pool_open(path, 0):
        Ok(_):
            assert(false, "zero pool opened")
        Err(_):
            assert(true, "")
    match pool_open(path, 2):
        Ok(pool):
            match pool_checkout(pool):
                Ok(co):
                    match db_exec(co.db, "INSERT INTO users(name, age) VALUES ('Cara', 41)", "[]"):
                        Ok(_):
                            assert(true, "")
                        Err(e):
                            assert(false, "pool insert failed")
                    let pool2 = pool_checkin(co)
                    match pool_close(pool2):
                        Ok(_):
                            assert(true, "")
                        Err(e):
                            assert(false, "pool close failed")
                Err(e):
                    assert(false, "checkout failed")
        Err(e):
            assert(false, "pool open failed")
fn main():
    log_info("db surface running")
    log_debug("debug line")
    log_warn("warn line")
    match db_open("{db}"):
        Ok(db):
            seed_users(db)
            assert_user_rows(db)
            match db_close(db):
                Ok(_):
                    assert(true, "")
                Err(e):
                    assert(false, "close failed")
        Err(e):
            assert(false, "open failed")
    assert_pool("{db}")
"#,
        db = db_path
    ));
    let module = check(&join(&sources), "log_db");
    run_ok(&module, "log_db");
    let _ = std::fs::remove_file(&db_path);
}
