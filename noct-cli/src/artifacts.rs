use std::path::{Path, PathBuf};

pub(crate) const ARTIFACTS_DIR: &str = ".noct/artifacts";

pub(crate) fn workspace_artifact_dir(project: &Path) -> Result<PathBuf, String> {
    Ok(crate::workspace::artifact_root(project)?.join(ARTIFACTS_DIR))
}

pub(crate) fn output_path(
    project: &Path,
    profile: &str,
    target: &str,
    backend: &str,
    product: &str,
    package: &str,
    filename: &str,
) -> Result<PathBuf, String> {
    Ok(workspace_artifact_dir(project)?
        .join(component(profile))
        .join(component(target))
        .join(component(backend))
        .join(component(product))
        .join(component(package))
        .join(component(filename)))
}

fn component(value: &str) -> String {
    let value: String = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.') {
                character
            } else {
                '_'
            }
        })
        .collect();
    if value.is_empty() || matches!(value.as_str(), "." | "..") {
        "_".to_string()
    } else {
        value
    }
}

#[cfg(test)]
mod tests {
    use super::component;

    #[test]
    fn artifact_path_components_cannot_escape_the_layout() {
        assert_eq!(component("../debug"), ".._debug");
        assert_eq!(component(".."), "_");
        assert_eq!(
            component("wasm32-unknown-unknown"),
            "wasm32-unknown-unknown"
        );
    }
}
