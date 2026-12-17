use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn scratch_dir() -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("noctivue-analyze-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&path).expect("create test directory");
    path
}

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_noct"))
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run noct analyze")
}

#[test]
fn analyze_json_reports_clean_and_erroneous_sources() {
    let dir = scratch_dir();
    let good = dir.join("good.nv");
    std::fs::write(&good, "main():\n    return\n").expect("write valid source");
    let output = run(&dir, &["analyze", "--json", good.to_str().unwrap()]);
    assert_eq!(
        output.status.code(),
        Some(0),
        "analysis failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid JSON analysis report");
    assert_eq!(report["summary"]["errors"], 0);
    assert_eq!(report["summary"]["warnings"], 0);
    assert!(report["diagnostics"].as_array().unwrap().is_empty());

    let bad = dir.join("bad.nv");
    std::fs::write(&bad, "main():\n    let value: String = 42\n").expect("write invalid source");
    let output = run(&dir, &["analyze", "--json", bad.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1));
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid JSON analysis report");
    assert!(report["summary"]["errors"].as_u64().unwrap() > 0);
    assert!(!report["diagnostics"].as_array().unwrap().is_empty());

    std::fs::remove_dir_all(dir).expect("remove test directory");
}
