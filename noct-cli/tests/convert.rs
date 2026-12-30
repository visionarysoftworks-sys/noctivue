use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn scratch_dir() -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("noctivue-convert-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&path).expect("create test directory");
    path
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_noct"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run noct convert")
}

#[test]
fn report_is_non_mutating_and_marks_parsed_legacy_source_for_review() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let source = "export fn double(n: Int) -> Int:\n    n * 2\n";
    std::fs::write(&source_path, source).expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--report",
            source_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "report failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid JSON report");
    assert_eq!(report["mode"], "report_only");
    assert_eq!(report["conversion_applied"], false);
    assert_eq!(report["source_changes"], 0);
    assert_eq!(report["summary"]["parsed"], 1);
    assert_eq!(report["summary"]["manual_review"], 1);
    assert_eq!(report["summary"]["automatic_conversions"], 0);
    assert_eq!(report["files"][0]["status"], "report_only_review_required");
    assert_eq!(
        report["files"][0]["top_level_item_counts"]["export_wrapper"],
        1
    );
    assert_eq!(report["files"][0]["top_level_item_counts"]["function"], 1);
    assert_eq!(
        std::fs::read_to_string(&source_path).expect("read source"),
        source
    );

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn report_retains_parser_diagnostics_for_invalid_source() {
    let dir = scratch_dir();
    let source_path = dir.join("invalid.nv");
    std::fs::write(&source_path, "fn broken(:\n").expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--report",
            source_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(output.status.code(), Some(1));

    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid JSON report");
    assert_eq!(report["files"][0]["status"], "report_only_parse_error");
    assert!(report["files"][0]["parse_error_count"].as_u64().unwrap() > 0);
    assert!(!report["files"][0]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());

    std::fs::remove_dir_all(dir).expect("remove test directory");
}
