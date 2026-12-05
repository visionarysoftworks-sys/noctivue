use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

#[test]
#[ignore = "requires npm ci and Playwright Chromium; run explicitly in browser-enabled CI"]
fn browser_renders_dashboard_values_from_wasm_exports() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf();
    let demo = root.join("examples").join("wasm_ui_demo");
    let source = demo.join("lib").join("main.nv");
    let browser_test = demo.join("tests").join("browser.cjs");
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("noctivue-wasm-browser-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create test directory");
    let wasm = dir.join("dashboard.wasm");

    let build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg(format!("--emit-wasm={}", wasm.display()))
        .output()
        .expect("run noct wasm build");
    assert!(
        build.status.success(),
        "WASM build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let browser = Command::new("node")
        .arg(&browser_test)
        .arg(&wasm)
        .current_dir(&demo)
        .output()
        .expect("run Playwright browser test");
    let cleanup = std::fs::remove_dir_all(&dir);
    assert!(
        browser.status.success(),
        "browser demo failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&browser.stdout),
        String::from_utf8_lossy(&browser.stderr)
    );
    cleanup.expect("remove test directory");
}
