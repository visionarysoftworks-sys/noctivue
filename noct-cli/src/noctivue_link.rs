use std::path::{Path, PathBuf};
use std::process::Command;

const OBJECTS: [&str; 3] = ["runtime.obj", "glue.obj", "kernel32.lib"];

fn runtime_dir() -> Result<PathBuf, String> {
    let candidates = if let Some(dir) = std::env::var_os("NOCT_RUNTIME_DIR") {
        vec![PathBuf::from(dir)]
    } else {
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                candidates.push(dir.join("runtime-noctivue"));
                if let Some(sdk_root) = dir.parent() {
                    candidates.push(sdk_root.join("lib/noctivue/runtime-native-nv"));
                }
            }
        }
        candidates
            .push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../runtime-native-nv/prebuilt"));
        candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../runtime-native-nv/build"));
        candidates
    };
    candidates
        .into_iter()
        .find(|dir| OBJECTS.iter().all(|name| dir.join(name).is_file()))
        .ok_or_else(|| {
            "Noctivue runtime objects not found; build runtime-native-nv or set NOCT_RUNTIME_DIR"
                .to_string()
        })
}

fn linker() -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("NOCT_LLD") {
        return Ok(PathBuf::from(path));
    }
    if Command::new("lld-link").arg("/?").output().is_ok() {
        return Ok(PathBuf::from("lld-link"));
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if let Some(sdk_root) = dir.parent() {
                candidates.push(sdk_root.join("tools/lld-link.exe"));
            }
        }
    }
    candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/lld-link.exe"));
    candidates
        .into_iter()
        .find(|path| path.is_file())
        .ok_or_else(|| "bundled lld-link not found; set NOCT_LLD or add lld-link to PATH".into())
}

pub fn link(object: &[u8], output: &Path) -> Result<(), String> {
    let runtime = runtime_dir()?;
    let linker = linker()?;
    let temporary = std::env::temp_dir().join(format!(
        "noct-app-{}-{}.obj",
        std::process::id(),
        output
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("output")
    ));
    std::fs::write(&temporary, object)
        .map_err(|error| format!("cannot write temporary object: {error}"))?;

    let status = Command::new(&linker)
        .args([
            "/nologo",
            "/machine:x64",
            "/entry:nv_start",
            "/subsystem:console",
            "/nodefaultlib",
            "/dynamicbase",
            "/nxcompat",
        ])
        .arg(format!("/out:{}", output.display()))
        .arg(&temporary)
        .args(OBJECTS.iter().map(|name| runtime.join(name)))
        .status();
    let cleanup = std::fs::remove_file(&temporary);

    match (status, cleanup) {
        (Ok(status), Ok(())) if status.success() => Ok(()),
        (Ok(status), Ok(())) => Err(format!("linker failed: {status}")),
        (Err(error), Ok(())) => Err(format!("cannot run `{}`: {error}", linker.display())),
        (status, Err(error)) => Err(format!(
            "cannot remove temporary object {} after linker result {status:?}: {error}",
            temporary.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noctivue_link_resolves_prebuilt_runtime_objects() {
        let prebuilt = Path::new(env!("CARGO_MANIFEST_DIR")).join("../runtime-native-nv/prebuilt");
        assert!(
            OBJECTS.iter().all(|name| prebuilt.join(name).is_file()),
            "prebuilt runtime objects must exist: {prebuilt:?}"
        );
    }
}
