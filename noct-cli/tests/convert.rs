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
fn report_is_non_mutating_and_lists_safe_conversion_candidates() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let source = "export fn double(n: Int) -> Int:\n    n * 2\n\nshift main():\n    println(\"{double(21)}\")\n";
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
    assert_eq!(report["summary"]["manual_review_items"], 0);
    assert_eq!(report["summary"]["automatic_conversion_candidates"], 1);
    assert_eq!(report["summary"]["automatic_conversions"], 0);
    assert_eq!(report["files"][0]["status"], "report_only");
    assert_eq!(report["files"][0]["automatic_conversion_candidates"], 1);
    assert_eq!(
        report["files"][0]["source_map"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        report["files"][0]["top_level_item_counts"]["export_wrapper"],
        1
    );
    assert_eq!(report["files"][0]["top_level_item_counts"]["function"], 2);
    assert_eq!(
        std::fs::read_to_string(&source_path).expect("read source"),
        source
    );

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_writes_a_reparsed_copy_and_preserves_input_visibility() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let output_path = dir.join("redesigned.nv");
    let source = "export fn double(n: Int) -> Int:\n    n * 2\n\nshift main():\n    println(\"{double(21)}\")\n";
    std::fs::write(&source_path, source).expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "conversion failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid JSON report");
    assert_eq!(report["conversion_applied"], true);
    assert_eq!(report["summary"]["automatic_conversions"], 1);
    assert_eq!(report["files"][0]["status"], "converted_supported_subset");
    assert_eq!(
        std::fs::read_to_string(&source_path).expect("read source"),
        source
    );
    assert_eq!(
        std::fs::read_to_string(&output_path).expect("read converted source"),
        "derive double(n: Int) -> Int:\n    n * 2\n\nshift main():\n    println(\"{double(21)}\")\n"
    );
    let execution = run(&dir, &["run", output_path.to_str().expect("path is UTF-8")]);
    assert_eq!(
        execution.status.code(),
        Some(0),
        "converted program failed: {}",
        String::from_utf8_lossy(&execution.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&execution.stdout), "42\n");

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_marks_unexported_legacy_functions_private() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let output_path = dir.join("redesigned.nv");
    let source = "fn increment(n: Int) -> Int:\n    n + 1\n";
    std::fs::write(&source_path, source).expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "conversion failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&output_path).expect("read converted source"),
        "private derive increment(n: Int) -> Int:\n    n + 1\n"
    );

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_converts_simple_exported_struct_and_runs_output() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let output_path = dir.join("redesigned.nv");
    let source = "export struct Point:\n    x: Int\n    y: Int\n\nshift main():\n    let point = Point { x: 2, y: 3 }\n    println(\"{point.x + point.y}\")\n";
    std::fs::write(&source_path, source).expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "conversion failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&output_path).expect("read converted source"),
        "archetype Point:\n    x: Int\n    y: Int\n\nshift main():\n    let point = Point { x: 2, y: 3 }\n    println(\"{point.x + point.y}\")\n"
    );
    let execution = run(&dir, &["run", output_path.to_str().expect("path is UTF-8")]);
    assert_eq!(
        execution.status.code(),
        Some(0),
        "converted program failed: {}",
        String::from_utf8_lossy(&execution.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&execution.stdout), "5\n");

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_marks_unexported_struct_private() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let output_path = dir.join("redesigned.nv");
    std::fs::write(&source_path, "struct Point:\n    x: Int\n").expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "conversion failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&output_path).expect("read converted source"),
        "private archetype Point:\n    x: Int\n"
    );

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn report_keeps_generic_structs_for_manual_review() {
    let dir = scratch_dir();
    let source_path = dir.join("generic.nv");
    std::fs::write(&source_path, "struct Box<T>:\n    value: T\n").expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--report",
            source_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(output.status.code(), Some(0));
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid JSON report");
    assert_eq!(report["summary"]["automatic_conversion_candidates"], 0);
    assert_eq!(report["summary"]["manual_review_items"], 1);
    assert!(report["files"][0]["manual_review_items"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("generic struct"));

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_converts_pure_single_return_function() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let output_path = dir.join("redesigned.nv");
    let source = "export fn triple(n: Int) -> Int:\n    return n * 3\n\nshift main():\n    println(\"{triple(4)}\")\n";
    std::fs::write(&source_path, source).expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "conversion failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let converted = std::fs::read_to_string(&output_path).expect("read converted source");
    assert!(converted.starts_with("derive triple(n: Int) -> Int:\n    return n * 3"));

    let execution = run(&dir, &["run", output_path.to_str().expect("path is UTF-8")]);
    assert_eq!(
        execution.status.code(),
        Some(0),
        "converted program failed: {}",
        String::from_utf8_lossy(&execution.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&execution.stdout), "12\n");

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_converts_pure_local_bindings_and_mutations() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let output_path = dir.join("redesigned.nv");
    let source = "export fn calculate(n: Int) -> Int:\n    let initial = n\n    var total: Int = initial\n    total = total + 2\n    total\n\nshift main():\n    println(\"{calculate(40)}\")\n";
    std::fs::write(&source_path, source).expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "conversion failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let converted = std::fs::read_to_string(&output_path).expect("read converted source");
    assert!(converted.contains(
        "derive calculate(n: Int) -> Int:\n    let initial: n\n    var total: Int <- initial\n    total: total + 2"
    ));

    let execution = run(&dir, &["run", output_path.to_str().expect("path is UTF-8")]);
    assert_eq!(
        execution.status.code(),
        Some(0),
        "converted program failed: {}",
        String::from_utf8_lossy(&execution.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&execution.stdout), "42\n");

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn report_keeps_immutable_local_assignment_for_manual_review() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let source = "fn invalid():\n    let value = 0\n    value = 1\n    value\n";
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
    assert_eq!(report["summary"]["automatic_conversion_candidates"], 0);
    assert_eq!(report["summary"]["manual_review_items"], 1);
    assert!(report["files"][0]["manual_review_items"][0]["reason"]
        .as_str()
        .unwrap()
        .contains("pure subset"));

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_converts_pure_loops_with_local_mutation() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let output_path = dir.join("redesigned.nv");
    let source = "export fn sum_range(n: Int) -> Int:\n    var total: Int = 0\n    for value in 0..n:\n        total = total + value\n    total\n\nexport fn sum_to(n: Int) -> Int:\n    var total: Int = 0\n    var i: Int = 0\n    while i < n:\n        total = total + i\n        i = i + 1\n    total\n\nshift main():\n    println(\"{sum_range(5)}\")\n    println(\"{sum_to(5)}\")\n";
    std::fs::write(&source_path, source).expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "conversion failed; stdout: {}; stderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let converted = std::fs::read_to_string(&output_path).expect("read converted source");
    assert!(converted.contains("derive sum_range"));
    assert!(converted.contains("total: total + value"));
    assert!(converted.contains("derive sum_to"));
    assert!(converted.contains("i: i + 1"));

    let execution = run(&dir, &["run", output_path.to_str().expect("path is UTF-8")]);
    assert_eq!(
        execution.status.code(),
        Some(0),
        "converted program failed: {}",
        String::from_utf8_lossy(&execution.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&execution.stdout), "10\n10\n");

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn report_keeps_effects_inside_pure_local_loops_for_review() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let source = "fn announce(n: Int) -> Int:\n    var i: Int = 0\n    while i < n:\n        println(\"{i}\")\n        i = i + 1\n    i\n";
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
    assert_eq!(report["summary"]["automatic_conversion_candidates"], 0);
    assert_eq!(report["summary"]["manual_review_items"], 1);

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_converts_pure_conditional_expression() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let output_path = dir.join("redesigned.nv");
    let source = "export fn abs_value(n: Int) -> Int:\n    if n < 0:\n        0 - n\n    else:\n        n\n\nshift main():\n    println(\"{abs_value(0 - 8)}\")\n    println(\"{abs_value(5)}\")\n";
    std::fs::write(&source_path, source).expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "conversion failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(std::fs::read_to_string(&output_path)
        .expect("read converted source")
        .starts_with("derive abs_value(n: Int) -> Int:\n    if n < 0:"));
    let execution = run(&dir, &["run", output_path.to_str().expect("path is UTF-8")]);
    assert_eq!(
        execution.status.code(),
        Some(0),
        "converted program failed: {}",
        String::from_utf8_lossy(&execution.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&execution.stdout), "8\n5\n");

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_converts_exhaustive_pure_literal_match_to_route() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let output_path = dir.join("redesigned.nv");
    let source = "export fn digit(value: Int) -> String:\n    match value:\n        0: \"zero\"\n        1: \"one\"\n        _: \"other\"\n\nshift main():\n    println(\"{digit(0)}\")\n    println(\"{digit(1)}\")\n    println(\"{digit(9)}\")\n";
    std::fs::write(&source_path, source).expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "conversion failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let converted = std::fs::read_to_string(&output_path).expect("read converted source");
    assert!(converted.contains("derive digit(value: Int) -> String:\n    route value:"));
    assert!(converted.contains("        otherwise: \"other\""));
    let execution = run(&dir, &["run", output_path.to_str().expect("path is UTF-8")]);
    assert_eq!(
        execution.status.code(),
        Some(0),
        "converted program failed: {}",
        String::from_utf8_lossy(&execution.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&execution.stdout),
        "zero\none\nother\n"
    );

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn report_keeps_match_without_final_wildcard_for_manual_review() {
    let dir = scratch_dir();
    let source_path = dir.join("partial.nv");
    std::fs::write(
        &source_path,
        "export fn label(value: Int) -> String:\n    match value:\n        0: \"zero\"\n        1: \"one\"\n",
    )
    .expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--report",
            source_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(output.status.code(), Some(0));
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid JSON report");
    assert_eq!(report["summary"]["automatic_conversion_candidates"], 0);
    assert_eq!(report["summary"]["manual_review_items"], 1);

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_rejects_conditional_without_a_value_for_every_path() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let output_path = dir.join("redesigned.nv");
    let source = "export fn partial(n: Int) -> Int:\n    if n < 0:\n        0 - n\n";
    std::fs::write(&source_path, source).expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(
        output.status.code(),
        Some(1),
        "an incomplete conditional must require manual review: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("manual_review_required"),
        "the converter must report a manual-review-only result:\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        !output_path.exists(),
        "the converter must not emit a misleading success-shaped output"
    );

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_refuses_to_overwrite_an_existing_output() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let output_path = dir.join("redesigned.nv");
    std::fs::write(&source_path, "export fn answer() -> Int: 42\n").expect("write source");
    std::fs::write(&output_path, "keep this file\n").expect("write existing output");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        std::fs::read_to_string(&output_path).expect("read existing output"),
        "keep this file\n"
    );

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn report_leaves_effectful_function_for_manual_review() {
    let dir = scratch_dir();
    let source_path = dir.join("effect.nv");
    std::fs::write(
        &source_path,
        "export fn announce() -> Unit:\n    println(\"hello\")\n",
    )
    .expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--report",
            source_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(output.status.code(), Some(0));
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid JSON report");
    assert_eq!(report["summary"]["automatic_conversion_candidates"], 0);
    assert_eq!(report["summary"]["manual_review_items"], 1);
    assert_eq!(
        report["files"][0]["manual_review_items"][0]["name"],
        "announce"
    );

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn report_rejects_non_primitive_operator_overloads() {
    let dir = scratch_dir();
    let source_path = dir.join("overloaded.nv");
    std::fs::write(
        &source_path,
        "struct Box:\n    value: Int\n\nexport fn combine(a: Box, b: Box) -> Box:\n    a + b\n",
    )
    .expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--report",
            source_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(output.status.code(), Some(0));
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid JSON report");
    assert_eq!(report["summary"]["automatic_conversion_candidates"], 1);
    assert_eq!(report["summary"]["manual_review_items"], 1);
    assert!(report["files"][0]["manual_review_items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["reason"].as_str().unwrap().contains("non-primitive")));

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_reports_partial_conversion_as_incomplete() {
    let dir = scratch_dir();
    let source_path = dir.join("mixed.nv");
    let output_path = dir.join("partial.nv");
    std::fs::write(
        &source_path,
        "export fn double(n: Int) -> Int:\n    n * 2\n\nexport fn announce() -> Unit:\n    println(\"hello\")\n",
    )
    .expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid JSON report");
    assert_eq!(
        report["files"][0]["status"],
        "converted_supported_subset_with_manual_review"
    );
    assert_eq!(report["summary"]["automatic_conversions"], 1);
    assert_eq!(report["summary"]["manual_review_items"], 1);
    let converted = std::fs::read_to_string(&output_path).expect("read partial output");
    assert!(converted.contains("derive double"));
    assert!(converted.contains("export fn announce"));

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_does_not_claim_completion_when_legacy_struct_remains() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let output_path = dir.join("partial.nv");
    std::fs::write(
        &source_path,
        "struct Legacy<T>:\n    value: T\n\nexport fn double(n: Int) -> Int:\n    n * 2\n",
    )
    .expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid JSON report");
    assert_eq!(
        report["files"][0]["status"],
        "converted_supported_subset_with_manual_review"
    );
    assert_eq!(report["summary"]["automatic_conversions"], 1);
    assert_eq!(report["summary"]["manual_review_items"], 1);
    let converted = std::fs::read_to_string(&output_path).expect("read partial output");
    assert!(converted.contains("struct Legacy<T>"));
    assert!(converted.contains("derive double"));

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn apply_does_not_claim_completion_for_legacy_exported_constants() {
    let dir = scratch_dir();
    let source_path = dir.join("legacy.nv");
    let output_path = dir.join("partial.nv");
    let source = "export const SCALE: Int = 12\n";
    std::fs::write(&source_path, source).expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--apply",
            source_path.to_str().expect("path is UTF-8"),
            "--output",
            output_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(output.status.code(), Some(1));
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid JSON report");
    assert_eq!(report["summary"]["automatic_conversions"], 0);
    assert_eq!(report["summary"]["manual_review_items"], 1);
    assert_eq!(report["files"][0]["status"], "manual_review_required");
    assert!(!output_path.exists());
    assert_eq!(
        std::fs::read_to_string(&source_path).expect("read source"),
        source
    );

    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn report_marks_unconverted_alias_and_ui_declarations_for_review() {
    let dir = scratch_dir();
    let source_path = dir.join("mixed.nv");
    std::fs::write(
        &source_path,
        "alias UserId: Int\n\nimport @ui\nmodel Counter:\n    value: 0\n",
    )
    .expect("write source");

    let output = run(
        &dir,
        &[
            "convert",
            "--report",
            source_path.to_str().expect("path is UTF-8"),
        ],
    );
    assert_eq!(output.status.code(), Some(0));
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("valid JSON report");
    assert_eq!(report["summary"]["automatic_conversion_candidates"], 0);
    assert_eq!(report["summary"]["manual_review_items"], 2);
    let reviews = report["files"][0]["manual_review_items"]
        .as_array()
        .expect("manual review array");
    assert!(reviews.iter().any(|item| item["name"] == "UserId"));
    assert!(reviews
        .iter()
        .any(|item| item["reason"].as_str().unwrap().contains("provider-aware")));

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
    assert_eq!(report["files"][0]["status"], "parse_error_manual_rewrite");
    assert!(report["files"][0]["parse_error_count"].as_u64().unwrap() > 0);
    assert!(!report["files"][0]["diagnostics"]
        .as_array()
        .unwrap()
        .is_empty());

    std::fs::remove_dir_all(dir).expect("remove test directory");
}
