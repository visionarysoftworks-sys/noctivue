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
fn ui_m2_browser_dashboard_renders_accessible_controls_and_supports_keyboard_events() {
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
    let initial_packaged_wasm = dir.join("initial-packaged.wasm");
    let rebuilt_source = dir.join("browser-rebuilt.nv");
    let rebuilt_wasm = dir.join("browser-rebuilt.wasm");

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
    let initial_copy = if package.status.success() {
        Some(
            std::fs::copy(
                release.join("target").join("ui-m2-browser.wasm"),
                &initial_packaged_wasm,
            )
            .expect("preserve initial packaged WASM"),
        )
    } else {
        None
    };
    let source_text = std::fs::read_to_string(&source).expect("read UI-M2 browser source");
    let rebuilt_text = source_text.replace("\"Noctivue Operations\"", "\"Noctivue Rebuilt\"");
    assert_ne!(
        source_text, rebuilt_text,
        "replace the initial dashboard title"
    );
    std::fs::write(&rebuilt_source, rebuilt_text).expect("write rebuilt UI-M2 source");
    let rebuilt_build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&rebuilt_source)
        .arg("--backend")
        .arg("wasm")
        .arg(format!("--emit-wasm={}", rebuilt_wasm.display()))
        .current_dir(&root)
        .output()
        .expect("run rebuilt UI-M2 browser WASM build");
    let rebuilt_package = if package.status.success() && rebuilt_build.status.success() {
        Some(
            Command::new("node")
                .arg(&package_script)
                .arg(&rebuilt_wasm)
                .arg(&release)
                .current_dir(&root)
                .output()
                .expect("package rebuilt static UI-M2 browser output"),
        )
    } else {
        None
    };
    let reload_browser = if rebuilt_package
        .as_ref()
        .map(|output| output.status.success())
        .unwrap_or(false)
    {
        Some(
            Command::new("node")
                .arg(&browser_test)
                .arg(&initial_packaged_wasm)
                .arg(release.join("examples").join("ui_m2").join("web"))
                .arg(release.join("target").join("ui-m2-browser.wasm"))
                .arg("Noctivue Operations")
                .arg("Noctivue Rebuilt")
                .current_dir(&root)
                .output()
                .expect("verify browser refresh after WASM rebuild"),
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
    let initial_copy = initial_copy.expect("initial WASM should be packaged");
    assert!(
        initial_copy > 0,
        "initial packaged WASM should not be empty"
    );
    assert!(
        rebuilt_build.status.success(),
        "rebuilt UI-M2 browser WASM build failed:\n{}",
        String::from_utf8_lossy(&rebuilt_build.stderr)
    );
    let rebuilt_package = rebuilt_package.expect("rebuilt static bundle should be packaged");
    assert!(
        rebuilt_package.status.success(),
        "rebuilt static UI-M2 packaging failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&rebuilt_package.stdout),
        String::from_utf8_lossy(&rebuilt_package.stderr)
    );
    let reload_browser = reload_browser.expect("rebuilt browser page should be tested");
    assert!(
        reload_browser.status.success(),
        "browser did not refresh after WASM rebuild:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&reload_browser.stdout),
        String::from_utf8_lossy(&reload_browser.stderr)
    );
    cleanup.expect("remove test directory");
}

#[test]
#[ignore = "requires npm ci and Playwright Chromium; run explicitly in browser-enabled CI"]
fn ui_engine_reference_testbench_runs_in_browser() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .to_path_buf();
    let source = root
        .join("examples")
        .join("ui_engine_reference")
        .join("lib")
        .join("browser.nv");
    let browser_test = root
        .join("examples")
        .join("ui_engine_reference")
        .join("web")
        .join("tests")
        .join("browser.cjs");
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "noctivue-ui-engine-reference-{}-{id}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create test directory");
    let wasm = dir.join("ui-engine-reference.wasm");

    let build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg("--backend")
        .arg("wasm")
        .arg(format!("--emit-wasm={}", wasm.display()))
        .current_dir(&root)
        .output()
        .expect("run UI Engine reference WASM build");
    assert!(
        build.status.success(),
        "UI Engine reference WASM build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let browser = Command::new("node")
        .arg(&browser_test)
        .arg(&wasm)
        .current_dir(&root)
        .output()
        .expect("run UI Engine reference Playwright test");
    let cleanup = std::fs::remove_dir_all(&dir);
    assert!(
        browser.status.success(),
        "UI Engine reference browser failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&browser.stdout),
        String::from_utf8_lossy(&browser.stderr)
    );
    cleanup.expect("remove test directory");
}
