use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn run_cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_noct"))
        .args(args)
        .output()
        .expect("run noct")
}

fn temp_dir() -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "noct-ui-engine-selection-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    dir
}

#[test]
fn new_engine_selection_is_platform_gated_without_legacy_fallback() {
    if cfg!(windows) {
        let dir = temp_dir();
        fs::write(dir.join("main.nv"), "main():\n    print(\"new-route\")\n").unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_noct"))
            .args(["run", "--ui-engine", "new", "main.nv"])
            .current_dir(&dir)
            .output()
            .expect("run Windows new-engine route");
        assert_eq!(
            output.status.code(),
            Some(0),
            "Windows new-engine route should dispatch: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"new-route");
        fs::remove_dir_all(dir).unwrap();
        return;
    }

    for args in [
        &["run", "--ui-engine", "new"][..],
        &["run", "--web", "--ui-engine=new"][..],
        &["build", "--ui-engine", "new"][..],
    ] {
        let output = run_cli(args);
        assert_eq!(output.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("new UI engine has no native adapter"),
            "unexpected error for {args:?}: {stderr}"
        );
    }
}

#[test]
fn legacy_selector_runs_the_current_interpreter() {
    let dir = temp_dir();
    fs::write(dir.join("main.nv"), "main():\n    print(\"legacy\")\n").unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .args(["run", "--ui-engine", "legacy", "main.nv"])
        .current_dir(&dir)
        .output()
        .expect("run legacy-selected program");

    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.stdout, b"legacy");
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn invalid_engine_selection_is_rejected() {
    let output = run_cli(&["run", "--ui-engine", "future"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("unknown UI engine"));
}
