use std::path::PathBuf;
use std::process::Command;

#[test]
fn ui_m2_accessibility_contract_example_runs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("run")
        .arg("lib/contract.nv")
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

#[test]
fn ui_m2_web_semantics_contract_runs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("run")
        .arg("lib/web_contract.nv")
        .current_dir(&example_dir)
        .output()
        .expect("run UI-M2 web semantics contract example");

    assert_eq!(
        output.status.code(),
        Some(0),
        "UI-M2 web semantics contract failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "ui-m2 web semantics contract ok\n"
    );
}

#[test]
fn ui_m2_standard_library_contract_runs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("run")
        .arg("lib/library_contract.nv")
        .current_dir(&example_dir)
        .output()
        .expect("run UI-M2 standard library contract example");

    assert_eq!(
        output.status.code(),
        Some(0),
        "UI-M2 standard library contract failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "ui-m2 library contract ok\n"
    );
}

#[test]
fn ui_dsl_without_render_host_fails_before_emitting_an_artifact() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let source =
        std::env::temp_dir().join(format!("noct-ui-dsl-unlowered-{}.nv", std::process::id()));
    let artifact = std::env::temp_dir().join(format!(
        "noct-ui-dsl-unlowered-{}{}",
        std::process::id(),
        std::env::consts::EXE_SUFFIX
    ));
    std::fs::write(
        &source,
        r#"import @ui
model Counter:
    value: Int <- 0
surface CounterView(counter: Counter):
    button(label: "Increment"):
        on tap [&mut counter](_event):
            counter.value: counter.value + 1
bind CounterView(Counter):
    window(title: "Counter")
"#,
    )
    .expect("write UI DSL build guard fixture");

    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&artifact)
        .current_dir(&example_dir)
        .output()
        .expect("run native build for unlowered UI DSL");
    let artifact_exists = artifact.exists();
    let _ = std::fs::remove_file(&source);
    let _ = std::fs::remove_file(&artifact);

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(1),
        "unlowered UI DSL must fail the native build:\n{stderr}"
    );
    let normalized_stderr = stderr.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        normalized_stderr.contains("E0210")
            && normalized_stderr.contains("no executable render")
            && normalized_stderr.contains("host yet")
            && normalized_stderr.contains("requires a connected UI")
            && normalized_stderr.contains("runtime and renderer"),
        "build should report the explicit render-host diagnostic:\n{stderr}"
    );
    assert!(
        !stderr.contains("E0201"),
        "the valid UI fixture must not hide an unrelated name-resolution error:\n{stderr}"
    );
    assert!(
        !artifact_exists,
        "failed UI DSL build must not leave a native artifact"
    );
}

#[test]
fn unbound_ui_surface_can_be_typechecked_without_starting_a_ui_runtime() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let source =
        std::env::temp_dir().join(format!("noct-ui-dsl-unbound-{}.nv", std::process::id()));
    std::fs::write(
        &source,
        r#"import @ui
surface Status:
    text(value: "Ready")
main():
    println("unbound UI surface ok")
"#,
    )
    .expect("write unbound UI surface fixture");

    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("run")
        .arg(&source)
        .current_dir(&example_dir)
        .output()
        .expect("run program with an unbound UI surface");
    let _ = std::fs::remove_file(&source);

    assert_eq!(
        output.status.code(),
        Some(0),
        "an unbound declarative surface must not require UI runtime lowering:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "unbound UI surface ok\n"
    );
}

#[test]
fn ui_m2_font_spec_wrapper_typechecks() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let source =
        std::env::temp_dir().join(format!("noct-ui-font-contract-{}.nv", std::process::id()));
    std::fs::write(
        &source,
        r#"import gui::assets as assets
import gui::fonts as fonts

fn acquire_font() -> Result<Int32, String>:
    match assets.bundled_font("Noct Sans", "noct-sans", "fonts/noct-sans.ttf", 14, 400, false):
        Err(error): Err(error)
        Ok(spec): fonts.acquire(spec)

main():
    println("ui-m2 font spec contract ok")
"#,
    )
    .expect("write GUI font wrapper contract");
    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("run")
        .arg(&source)
        .current_dir(&example_dir)
        .output()
        .expect("run GUI font wrapper contract");
    let _ = std::fs::remove_file(&source);

    assert_eq!(
        output.status.code(),
        Some(0),
        "GUI font wrapper failed to typecheck:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "ui-m2 font spec contract ok\n"
    );
}

#[cfg(windows)]
#[test]
fn ui_scroll_ffi_builds_and_runs_with_cranelift() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let source = std::env::temp_dir().join(format!("noct-ui-scroll-ffi-{}.nv", std::process::id()));
    let executable =
        std::env::temp_dir().join(format!("noct-ui-scroll-ffi-{}.exe", std::process::id()));
    std::fs::write(
        &source,
        r#"import gui::scroll as scroll

extern "C" fn noctivue_gui_animation_create(from: Float, to: Float, duration_millis: Int, easing: Int32, reduced_motion: Int32) -> Int32
extern "C" fn noctivue_gui_animation_tick_all(seconds: Float) -> Int32
extern "C" fn noctivue_gui_animation_value(id: Int32) -> Float
extern "C" fn noctivue_gui_animation_destroy(id: Int32) -> Int32

main():
    match scroll::create_scroll_view(2000.0, 500.0):
        Err(error): println(error)
        Ok(parent):
            match scroll::create_nested_scroll_view(parent, 140.0, 100.0):
                Err(error): println(error)
                Ok(child):
                    scroll::scroll_by(child, 60.0, 0.02)
                    match scroll::scroll_offset(child):
                        Err(error): println(error)
                        Ok(_):
                            match scroll::scroll_offset(parent):
                                Err(error): println(error)
                                Ok(_): println("scroll ffi ok")
                    scroll::destroy_scroll_view(child)
                    scroll::destroy_scroll_view(parent)
                    unsafe:
                        let animation_id = noctivue_gui_animation_create(0.0, 100.0, 1000, 0, 0)
                        noctivue_gui_animation_tick_all(0.5)
                        let _value = noctivue_gui_animation_value(animation_id)
                        noctivue_gui_animation_destroy(animation_id)
                    println("animation ffi ok")
"#,
    )
    .expect("write native scroll ABI contract");
    let nir_path =
        std::env::temp_dir().join(format!("noct-ui-scroll-nir-{}.nvir", std::process::id()));
    let nir_output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("build")
        .arg(format!("--emit-nir={}", nir_path.display()))
        .arg(&source)
        .current_dir(&example_dir)
        .output()
        .expect("emit native scroll ABI NIR");
    assert_eq!(
        nir_output.status.code(),
        Some(0),
        "scroll ABI NIR emission failed:\n{}",
        String::from_utf8_lossy(&nir_output.stderr)
    );
    let build = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("build")
        .arg("--backend")
        .arg("cranelift")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .current_dir(&example_dir)
        .output()
        .expect("build native scroll ABI contract");
    let _ = std::fs::remove_file(&source);
    assert_eq!(
        build.status.code(),
        Some(0),
        "native scroll ABI build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&executable)
        .output()
        .expect("run native scroll ABI contract");
    let _ = std::fs::remove_file(&executable);
    assert_eq!(
        run.status.code(),
        Some(0),
        "native scroll ABI contract failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "scroll ffi ok\nanimation ffi ok\n"
    );
}

#[cfg(windows)]
#[test]
fn ui_m2_font_spec_wrapper_builds_with_cranelift() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let source =
        std::env::temp_dir().join(format!("noct-ui-font-native-{}.nv", std::process::id()));
    let executable =
        std::env::temp_dir().join(format!("noct-ui-font-native-{}.exe", std::process::id()));
    std::fs::write(
        &source,
        r#"import gui::assets as assets
import gui::fonts as fonts

fn acquire_font() -> Result<Int32, String>:
    match assets.bundled_font("Noct Sans", "noct-sans", "fonts/noct-sans.ttf", 14, 400, false):
        Err(error): Err(error)
        Ok(spec): fonts.acquire(spec)

main():
    println("font compile contract")
"#,
    )
    .expect("write native font wrapper contract");
    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("build")
        .arg("--backend")
        .arg("cranelift")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .current_dir(&example_dir)
        .output()
        .expect("build native font wrapper contract with Cranelift");
    let _ = std::fs::remove_file(&source);

    assert_eq!(
        output.status.code(),
        Some(0),
        "Cranelift font wrapper build failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        executable.is_file(),
        "Cranelift font wrapper executable was not produced"
    );
    std::fs::remove_file(executable).expect("remove native font wrapper executable");
}

#[cfg(windows)]
#[test]
fn ui_m2_font_spec_wrapper_builds_with_llvm() {
    if !Command::new("clang")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
    {
        eprintln!("Skipping native LLVM font wrapper build: clang is not installed");
        return;
    }

    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let source = std::env::temp_dir().join(format!("noct-ui-font-llvm-{}.nv", std::process::id()));
    let executable =
        std::env::temp_dir().join(format!("noct-ui-font-llvm-{}.exe", std::process::id()));
    std::fs::write(
        &source,
        r#"import gui::assets as assets
import gui::fonts as fonts

fn acquire_font() -> Result<Int32, String>:
    match assets.bundled_font("Noct Sans", "noct-sans", "fonts/noct-sans.ttf", 14, 400, false):
        Err(error): Err(error)
        Ok(spec): fonts.acquire(spec)

main():
    println("font compile contract")
"#,
    )
    .expect("write LLVM font wrapper contract");
    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("build")
        .arg("--backend")
        .arg("llvm")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .current_dir(&example_dir)
        .output()
        .expect("build native font wrapper contract with LLVM");
    let _ = std::fs::remove_file(&source);

    assert_eq!(
        output.status.code(),
        Some(0),
        "LLVM font wrapper build failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        executable.is_file(),
        "LLVM font wrapper executable was not produced"
    );
    std::fs::remove_file(executable).expect("remove LLVM font wrapper executable");
}

#[test]
fn ui_m2_frontend_facade_runs_with_one_import() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_demo");
    let index = root.join("noct-cli/tests/fixtures/registry-production");
    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("run")
        .arg("--index")
        .arg(&index)
        .arg("lib/main.nv")
        .current_dir(&example_dir)
        .output()
        .expect("run the single-import UI facade example");

    assert_eq!(
        output.status.code(),
        Some(0),
        "single-import UI facade failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.trim_end().ends_with("single-import ui facade ok"),
        "unexpected stdout:\n{stdout}"
    );
}

#[test]
fn ui_m2_application_handler_contract_runs() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("run")
        .arg("lib/application_contract.nv")
        .current_dir(&example_dir)
        .output()
        .expect("run UI-M2 application handler contract example");

    assert_eq!(
        output.status.code(),
        Some(0),
        "UI-M2 application contract failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "ui-m2 application contract ok\n"
    );
}

#[cfg(windows)]
#[test]
fn ui_m2_windows_example_builds_as_a_native_executable() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let executable = std::env::temp_dir().join(format!("noct-ui-m2-{}.exe", std::process::id()));
    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("build")
        .arg("-o")
        .arg(&executable)
        .current_dir(&example_dir)
        .output()
        .expect("build UI-M2 Windows application");

    assert_eq!(
        output.status.code(),
        Some(0),
        "UI-M2 Windows build failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains(".exe"),
        "Windows build should report a native executable path:\n{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        executable.is_file(),
        "Windows native executable was not produced at {}",
        executable.display()
    );
    let bytes = std::fs::read(&executable).expect("read UI-M2 Windows executable");
    assert!(bytes.starts_with(b"MZ"), "output should be a PE executable");
    let pe_offset = u32::from_le_bytes(
        bytes
            .get(0x3c..0x40)
            .expect("PE offset should exist")
            .try_into()
            .expect("PE offset should be four bytes"),
    ) as usize;
    assert_eq!(
        bytes.get(pe_offset..pe_offset + 4),
        Some(b"PE\0\0".as_slice()),
        "output should contain a PE signature"
    );
    assert_eq!(
        bytes.get(pe_offset + 4..pe_offset + 6),
        Some(&[0x64, 0x86][..]),
        "UI-M2 executable should target the Win64 x86_64 ABI"
    );
    std::fs::remove_file(executable).expect("remove temporary UI-M2 executable");
}

#[cfg(windows)]
#[test]
fn ui_m2_orbit_desk_builds_as_a_native_executable() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let executable =
        std::env::temp_dir().join(format!("noct-orbit-desk-{}.exe", std::process::id()));
    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("build")
        .arg("lib/orbit_desk.nv")
        .arg("-o")
        .arg(&executable)
        .current_dir(&example_dir)
        .output()
        .expect("build Orbit Desk Windows application");

    assert_eq!(
        output.status.code(),
        Some(0),
        "Orbit Desk build failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        executable.is_file(),
        "Orbit Desk executable was not produced at {}",
        executable.display()
    );
    std::fs::remove_file(executable).expect("remove temporary Orbit Desk executable");
}

#[cfg(windows)]
#[test]
fn ui_m2_managed_runner_accepts_named_callbacks_and_resource_setup() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let example_dir = root.join("examples").join("ui_m2");
    let temp = std::env::temp_dir();
    let source = temp.join(format!("noct-ui-handler-{}.nv", std::process::id()));
    let executable = temp.join(format!("noct-ui-handler-{}.exe", std::process::id()));
    std::fs::write(
        &source,
        r#"import gui::application as application
import gui::images as images
import gui::canvas as canvas
import gui::events as events
import gui::widget as widget
import gui::retained as retained
import gui::windows as windows

fn prepare(widgets: [widget::Widget]) -> Result<[widget::Widget], String>:
    match images.acquire("images/splash.png"):
        Err(error): Err(error)
        Ok(image_id):
            match windows.create_bundled_font("Noct Sans", "fonts/noct-sans.ttf", 14, 400, false):
                Err(error): Err(error)
                Ok(font_id):
                    match widget.with_image(widgets[0], image_id):
                        Err(error): Err(error)
                        Ok(image_widget):
                            match widget.with_font(image_widget, font_id):
                                Err(error): Err(error)
                                Ok(font_widget): Ok([font_widget])

fn on_event(event: events::GuiEvent, widgets: [widget::Widget]) -> Result<[widget::Widget], String>:
    match event:
        ControlActivated(_):
            if widgets.length == 0:
                Err("no widget state")
            else:
                Ok([widget.with_text(widgets[0], "Activated")])
        _: Ok(widgets)

fn on_retained_event(event: events::GuiEvent, tree: retained::RetainedTree) -> Result<retained::RetainedTree, String>:
    Ok(tree)

fn prepare_tree(tree: retained::RetainedTree) -> Result<retained::RetainedTree, String>:
    Ok(tree)

main():
    let image = widget.image(canvas.rect(0, 0, 100, 100), "Splash")
    let widgets = [image]
    let title = "Resource setup test"
    let background = canvas.rgb(24, 26, 30)
    let setup_result = application.run_with_setup(title, 320, 200, widgets, background, prepare)
    let button = widget.button(canvas.rect(0, 0, 100, 40), "Save")
    let result = application.run_with_handler(title, 320, 200, [button], background, on_event)
    let retained_result = application.run_retained_with_handler(title, 320, 200, retained.empty(), background, on_retained_event)
    let retained_setup_result = application.run_retained_with_setup_and_handler(title, 320, 200, retained.empty(), background, prepare_tree, on_retained_event)
    match result:
        Ok(_): println("closed")
        Err(error): println(error)
"#,
    )
    .expect("write managed UI handler fixture");

    let output = Command::new(env!("CARGO_BIN_EXE_noct"))
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .current_dir(&example_dir)
        .output()
        .expect("build managed UI handler fixture");

    let _ = std::fs::remove_file(&source);
    let _ = std::fs::remove_file(&executable);
    assert_eq!(
        output.status.code(),
        Some(0),
        "managed UI handler build failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
