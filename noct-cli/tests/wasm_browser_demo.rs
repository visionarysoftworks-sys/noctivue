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

#[test]
#[ignore = "requires npm ci and Playwright Chromium; run explicitly in browser-enabled CI"]
fn ui_m2_browser_dashboard_renders_and_supports_keyboard_refresh() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf();
    let source = root
        .join("examples")
        .join("ui_m2")
        .join("lib")
        .join("browser.nv");
    let browser_test = root
        .join("examples")
        .join("ui_m2")
        .join("web")
        .join("tests")
        .join("browser.cjs");
    let package_script = root
        .join("examples")
        .join("ui_m2")
        .join("web")
        .join("package-static.mjs");
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "noctivue-ui-m2-browser-{}-{id}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create test directory");
    let wasm = dir.join("ui-m2-browser.wasm");
    let release = dir.join("release");

    let build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg("--backend")
        .arg("wasm")
        .arg(format!("--emit-wasm={}", wasm.display()))
        .current_dir(&root)
        .output()
        .expect("run UI-M2 browser WASM build");
    assert!(
        build.status.success(),
        "UI-M2 browser WASM build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let browser = Command::new("node")
        .arg(&browser_test)
        .arg(&wasm)
        .current_dir(&root)
        .output()
        .expect("run UI-M2 Playwright browser test");
    let package = Command::new("node")
        .arg(&package_script)
        .arg(&wasm)
        .arg(&release)
        .current_dir(&root)
        .output()
        .expect("package static UI-M2 browser output");
    let packaged_browser = if package.status.success() {
        Some(
            Command::new("node")
                .arg(&browser_test)
                .arg(release.join("target").join("ui-m2-browser.wasm"))
                .arg(release.join("examples").join("ui_m2").join("web"))
                .current_dir(&root)
                .output()
                .expect("run packaged UI-M2 Playwright browser test"),
        )
    } else {
        None
    };
    let cleanup = std::fs::remove_dir_all(&dir);
    assert!(
        browser.status.success(),
        "UI-M2 browser host failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&browser.stdout),
        String::from_utf8_lossy(&browser.stderr)
    );
    assert!(
        package.status.success(),
        "static UI-M2 packaging failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&package.stdout),
        String::from_utf8_lossy(&package.stderr)
    );
    let packaged_browser = packaged_browser.expect("static bundle should be packaged");
    assert!(
        packaged_browser.status.success(),
        "static UI-M2 browser output failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&packaged_browser.stdout),
        String::from_utf8_lossy(&packaged_browser.stderr)
    );
    cleanup.expect("remove test directory");
}
