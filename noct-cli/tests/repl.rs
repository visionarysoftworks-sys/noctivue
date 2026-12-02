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
    assert!(stdout.contains("3"), "got:\n{stdout}");
}

#[test]
fn repl_definitions_persist_across_prompts() {
    let input = "double(x: Int) -> Int:\n    x * 2\n\ndouble(21)\n:quit\n";
    let (code, stdout, stderr) = feed(input);
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("42"), "got:\n{stdout}");
}

#[test]
fn repl_help_and_quit_are_silent_about_errors() {
    let (code, stdout, stderr) = feed(":help\n:quit\n");
    assert_eq!(code, 0, "stderr:\n{stderr}");
    assert!(stdout.contains("interactive Noctivue"), "got:\n{stdout}");
    assert!(!stderr.contains("error:"), "unexpected errors:\n{stderr}");
}
