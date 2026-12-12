use std::path::PathBuf;
use std::process::Command;

#[test]
fn ui_m2_accessibility_contract_example_runs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("run")
        .arg("main.nv")
        .current_dir(&example_dir)
        .output()
        .expect("run UI-M2 accessibility contract example");

    assert_eq!(
        output.status.code(),
        Some(0),
        "UI-M2 example failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "ui-m2 accessibility contract ok\n"
    );
}
