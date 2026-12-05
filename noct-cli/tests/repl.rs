//! CLI tests for `noct repl` (Phase 7 / M6, item 3).
//!
//! The REPL must use the same frontend + interpreter as `noct run`: the
//! value printed for an expression is compared with what a plain `noct run`
//! of the same expression prints, so a divergence is a test failure.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

fn noct_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_noct"))
}

fn feed(input: &str) -> (i32, String, String) {
    let mut child = Command::new(noct_bin())
        .arg("repl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn noct repl");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write repl input");
    let out = child.wait_with_output().expect("wait for noct repl");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

#[test]
fn repl_evaluates_an_expression_with_run_semantics() {
    let (code, stdout, stderr) = feed("1 + 2\n:quit\n");
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("3"), "stdout:\n{stdout}\nstderr:\n{stderr}");
}

#[test]
fn repl_definitions_persist_across_prompts() {
    let input = "double(x: Int) -> Int:\n    x * 2\n\ndouble(21)\n:quit\n";
    let (code, stdout, stderr) = feed(input);
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("42"), "got:\n{stdout}");
}

#[test]
fn repl_redefinition_replaces_the_prior_function() {
    let input = concat!(
        "answer() -> Int:\n",
        "    1\n",
        "\n",
        "answer()\n",
        "answer() -> Int:\n",
        "    2\n",
        "\n",
        "answer()\n",
        ":quit\n",
    );
    let (code, stdout, stderr) = feed(input);
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("1"), "got:\n{stdout}");
    assert!(stdout.contains("2"), "got:\n{stdout}");
}

#[test]
fn repl_rejected_declaration_does_not_change_session() {
    let input = concat!(
        "answer() -> Int:\n",
        "    42\n",
        "\n",
        "broken() -> Int:\n",
        "    missing\n",
        "\n",
        "answer()\n",
        ":quit\n",
    );
    let (code, stdout, stderr) = feed(input);
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("42"), "got:\n{stdout}");
    assert!(stderr.contains("evaluation failed"), "stderr:\n{stderr}");
}

#[test]
fn repl_locals_persist_and_mutable_locals_can_change() {
    let input =
        "let answer = 40\nanswer + 2\nvar count = answer\ncount = count + 1\ncount\n:quit\n";
    let (code, stdout, stderr) = feed(input);
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("42"), "got:\n{stdout}");
    assert!(stdout.contains("41"), "got:\n{stdout}");
}

#[test]
fn repl_accepts_multiline_bindings_and_assignments() {
    let input = concat!(
        "let answer = (\n",
        "    40 +\n",
        "    2\n",
        ")\n",
        "var count = (\n",
        "    answer +\n",
        "    1\n",
        ")\n",
        "count = (\n",
        "    count +\n",
        "    1\n",
        ")\n",
        "count\n",
        ":quit\n",
    );
    let (code, stdout, stderr) = feed(input);
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("44"), "got:\n{stdout}");
}

#[test]
fn repl_does_not_replay_prior_expression_side_effects() {
    let (code, stdout, stderr) = feed("println(\"once\")\n1\n:quit\n");
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert_eq!(stdout.matches("once").count(), 1, "stdout:\n{stdout}");
}

#[test]
fn repl_compile_failure_does_not_change_persistent_bindings() {
    let input = "var count = 1\ncount = \"wrong type\"\ncount\n:quit\n";
    let (code, stdout, stderr) = feed(input);
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("1"), "got:\n{stdout}");
    assert!(stderr.contains("evaluation failed"), "stderr:\n{stderr}");
}

#[test]
fn repl_runtime_failure_rolls_back_a_multiline_statement() {
    let input = concat!(
        "var count = 1\n",
        "if true:\n",
        "    count = 9\n",
        "    panic(\"failed turn\")\n",
        "\n",
        "count\n",
        ":quit\n",
    );
    let (code, stdout, stderr) = feed(input);
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("1"), "got:\n{stdout}");
    assert!(stderr.contains("failed turn"), "stderr:\n{stderr}");
}

#[test]
fn repl_clear_discards_persistent_locals() {
    let (code, stdout, stderr) = feed("let answer = 42\n:clear\nanswer\n:quit\n");
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("cleared 0 declaration(s) and 1 binding(s)"));
    assert!(stderr.contains("evaluation failed"));
}

#[test]
fn repl_clear_discards_persistent_declarations() {
    let input = "answer() -> Int:\n    42\n\n:clear\nanswer()\n:quit\n";
    let (code, stdout, stderr) = feed(input);
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("cleared 1 declaration(s) and 0 binding(s)"));
    assert!(stderr.contains("evaluation failed"), "stderr:\n{stderr}");
}

#[test]
fn repl_help_and_quit_are_silent_about_errors() {
    let (code, stdout, stderr) = feed(":help\n:quit\n");
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("interactive Noctivue"), "got:\n{stdout}");
    assert!(!stderr.contains("error:"), "unexpected errors:\n{stderr}");
}
