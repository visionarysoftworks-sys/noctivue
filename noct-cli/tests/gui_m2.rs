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
