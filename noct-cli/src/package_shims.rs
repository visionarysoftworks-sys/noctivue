use crate::manifest::{
    BuildKind, Descriptor, Integration, LockedPackage, RuntimeArtifact, Source, Tier,
};
use crate::store::Store;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

#[derive(Debug, Clone)]
pub(crate) struct RuntimeFile {
    pub source: PathBuf,
    pub name: String,
}

#[derive(Debug, Clone)]
pub(crate) struct CxxSource {
    pub source: PathBuf,
    pub include_root: PathBuf,
    generated: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct NativeShimPlan {
    pub target: Option<String>,
    pub module_sources: Vec<(PathBuf, String)>,
    pub cxx_sources: Vec<CxxSource>,
    pub wasm_rust: Vec<String>,
    pub foreign_rust: Vec<String>,
    pub link_files: Vec<PathBuf>,
    pub search_paths: Vec<PathBuf>,
    pub libraries: Vec<String>,
    pub flags: Vec<String>,
    pub runtime_files: Vec<RuntimeFile>,
}

struct PackageRoot {
    name: String,
    tier: Tier,
    path: PathBuf,
    integration: Integration,
}

pub(crate) fn prepare(project: &Path) -> Result<NativeShimPlan, String> {
    let target = host_target()?;
    prepare_for_target(project, &target)
}

pub(crate) fn prepare_for_target(project: &Path, target: &str) -> Result<NativeShimPlan, String> {
    let (manifest, lock_path) = match crate::workspace::package_context(project, None)? {
        Some(context) => context,
        None => {
            let manifest_path = project.join("nestpkg.nvpm");
            let text = match std::fs::read_to_string(&manifest_path) {
                Ok(text) => text,
                Err(_) => return Ok(NativeShimPlan::default()),
            };
            let manifest = crate::manifest::parse_manifest(&text)
                .map_err(|error| format!("invalid manifest: {error}"))?;
            (manifest, project.join("nestpkg.lock"))
        }
    };
    let package_base = lock_path.parent().unwrap_or(project);
    let lock = match std::fs::read_to_string(&lock_path) {
        Ok(text) => Some(
            crate::manifest::parse_lockfile(&text)
                .map_err(|error| format!("invalid lockfile: {error}"))?,
        ),
        Err(_) => None,
    };

    let shim_dependencies = manifest
        .dependencies
        .iter()
        .filter(|dependency| {
            matches!(
                dependency.tier,
                Tier::CShim | Tier::CxxShim | Tier::WasmComponent | Tier::ForeignRuntime
            )
        })
        .collect::<Vec<_>>();
    if shim_dependencies.is_empty() {
        return Ok(NativeShimPlan::default());
    }

    let target = target.to_owned();
    let store = Store::open();
    let mut packages = Vec::new();
    for dependency in shim_dependencies {
        let (root, integration) = match &dependency.source {
            Source::Path(relative) => {
                let root = package_base.join(relative);
                let provider_path = root.join("nestpkg.nvpm");
                let provider_text = std::fs::read_to_string(&provider_path).map_err(|error| {
                    format!(
                        "shim dependency `{}` has no readable provider manifest at {}: {error}",
                        dependency.name,
                        provider_path.display()
                    )
                })?;
                let provider =
                    crate::manifest::parse_manifest(&provider_text).map_err(|error| {
                        format!(
                            "invalid manifest for shim dependency `{}`: {error}",
                            dependency.name
                        )
                    })?;
                if provider.package.name != dependency.name {
                    return Err(format!(
                        "shim dependency `{}` resolves to package `{}` at {}",
                        dependency.name,
                        provider.package.name,
                        root.display()
                    ));
                }
                let locked = lock.as_ref().and_then(|lock| {
                    lock.packages
                        .iter()
                        .find(|package| package.name == dependency.name)
                });
                let integration = locked
                    .and_then(|package| package.integration.clone())
                    .or(provider.package.integration)
                    .ok_or_else(|| {
                        format!(
                            "shim dependency `{}` has no provider integration metadata",
                            dependency.name
                        )
                    })?;
                (root, integration)
            }
            Source::Registry => {
                let locked = lock
                    .as_ref()
                    .and_then(|lock| {
                        lock.packages
                            .iter()
                            .find(|package| package.name == dependency.name)
                    })
                    .ok_or_else(|| {
                        format!(
                            "shim dependency `{}` is not present in the lockfile",
                            dependency.name
                        )
                    })?;
                let root = registry_root(locked, &store)?;
                let integration = locked.integration.clone().ok_or_else(|| {
                    format!(
                        "shim dependency `{}` has no provider integration metadata in the lockfile",
                        dependency.name
                    )
                })?;
                (root, integration)
            }
            Source::Git { .. } => {
                return Err(format!(
                    "shim dependency `{}` uses a Git source, which native package builds do not support yet",
                    dependency.name
                ));
            }
        };
        packages.push(PackageRoot {
            name: dependency.name.clone(),
            tier: dependency.tier,
            path: root,
            integration,
        });
    }

    let mut plan = NativeShimPlan::default();
    plan.target = Some(target.clone());
    let mut runtime_names = BTreeMap::<String, PathBuf>::new();
    for package in packages {
        if package.tier == Tier::ForeignRuntime {
            if !package.integration.artifacts.is_empty() || package.integration.link.is_some() {
                return Err(format!(
                    "foreign-runtime dependency `{}` cannot declare target artifacts or native link inputs",
                    package.name
                ));
            }
            let (runtime, version, entrypoint, bindings) = match &package.integration.descriptor {
                Some(Descriptor::ForeignRuntime {
                    runtime,
                    version,
                    entrypoint,
                    bindings,
                }) => (runtime, version, entrypoint, bindings),
                _ => {
                    return Err(format!(
                        "foreign-runtime dependency `{}` must declare a foreign-runtime descriptor",
                        package.name
                    ));
                }
            };
            if runtime != "node" || version != "24.23.0" {
                return Err(format!(
                    "foreign-runtime dependency `{}` declares {runtime} {version}; M7 supports node 24.23.0",
                    package.name
                ));
            }
            if let Some(entrypoint) = entrypoint {
                checked_package_file(
                    &package.path,
                    entrypoint,
                    None,
                    &format!("foreign-runtime entrypoint for `{}`", package.name),
                )?;
            }
            let bindings_path = checked_package_file(
                &package.path,
                bindings,
                None,
                &format!("foreign-runtime bindings for `{}`", package.name),
            )?;
            let bindings_json = std::fs::read_to_string(&bindings_path).map_err(|error| {
                format!(
                    "cannot read foreign-runtime bindings {}: {error}",
                    bindings_path.display()
                )
            })?;
            let package_id = crate::wasm_component::encode_identifier(&package.name);
            let runtime_root = format!("noct_modules/{package_id}");
            let module = match entrypoint {
                Some(entrypoint) => format!("./{runtime_root}/{entrypoint}"),
                None => format!("./{runtime_root}"),
            };
            let generated =
                crate::foreign_runtime::generate_bindings(&bindings_json, &package.name, &module)
                    .map_err(|error| {
                    format!(
                        "invalid bindings for foreign-runtime dependency `{}`: {error}",
                        package.name
                    )
                })?;
            let generated_nv = PathBuf::from(format!(
                "__noctivue_generated_{}_foreign_bindings.nv",
                package_id
            ));
            plan.module_sources.push((generated_nv, generated.noct));
            plan.foreign_rust.push(generated.rust);
            add_foreign_runtime_tree(
                &package.path,
                &runtime_root,
                &package_id,
                &mut runtime_names,
                &mut plan.runtime_files,
            )?;
            continue;
        }

        if let Some(link) = &package.integration.link {
            for path in &link.search_paths {
                let directory = checked_package_directory(&package.path, path)?;
                plan.search_paths.push(directory);
            }
            plan.libraries.extend(link.libraries.iter().cloned());
            plan.flags.extend(link.flags.iter().cloned());
        }

        if package.tier == Tier::CShim && package.integration.artifacts.is_empty() {
            return Err(format!(
                "C shim dependency `{}` must declare a target link artifact",
                package.name
            ));
        }
        let artifact = select_optional_artifact(&package, &target)?;
        if package.tier == Tier::WasmComponent {
            let artifact = artifact.ok_or_else(|| {
                format!(
                    "WASM component dependency `{}` must declare a target component artifact",
                    package.name
                )
            })?;
            if Path::new(&artifact.path)
                .extension()
                .and_then(|extension| extension.to_str())
                != Some("wasm")
            {
                return Err(format!(
                    "WASM component dependency `{}` artifact `{}` must have a .wasm extension",
                    package.name, artifact.path
                ));
            }
            let component = checked_package_file(
                &package.path,
                &artifact.path,
                artifact.content.as_deref(),
                &format!("WASM component artifact for `{}`", package.name),
            )?;
            let (wit_file, world, wit_package) = match &package.integration.descriptor {
                Some(Descriptor::Wit {
                    file,
                    world,
                    package,
                }) => (file, world.as_deref(), package.as_deref()),
                _ => {
                    return Err(format!(
                        "WASM component dependency `{}` must declare a WIT descriptor",
                        package.name
                    ));
                }
            };
            let wit_file = checked_package_file(
                &package.path,
                wit_file,
                None,
                &format!("WIT descriptor for `{}`", package.name),
            )?;
            let component_file = format!(
                "noct_component_{}.wasm",
                crate::wasm_component::encode_identifier(&package.name)
            );
            let generated = crate::wasm_component::generate(
                &wit_file,
                world,
                wit_package,
                &package.name,
                &component_file,
            )
            .map_err(|error| {
                format!(
                    "invalid WIT descriptor for WASM component dependency `{}`: {error}",
                    package.name
                )
            })?;
            let generated_nv = PathBuf::from(format!(
                "__noctivue_generated_{}_wasm_bindings.nv",
                crate::wasm_component::encode_identifier(&package.name)
            ));
            plan.module_sources.push((generated_nv, generated.noct));
            plan.wasm_rust.push(generated.rust);
            add_runtime_source(
                &component_file,
                component,
                &mut runtime_names,
                &mut plan.runtime_files,
            )?;
        } else if let Some(artifact) = artifact {
            let link_path = checked_package_file(
                &package.path,
                &artifact.path,
                artifact.content.as_deref(),
                &format!("link artifact for `{}`", package.name),
            )?;
            plan.link_files.push(link_path);
            for sidecar in &artifact.runtime {
                add_runtime_file(
                    &package,
                    sidecar,
                    &mut runtime_names,
                    &mut plan.runtime_files,
                )?;
            }
        }

        if package.tier == Tier::CxxShim {
            let (declared_headers, binding_path) = match &package.integration.descriptor {
                Some(Descriptor::CHeaders {
                    headers,
                    bindings: Some(path),
                    ..
                }) => (headers, path),
                _ => {
                    return Err(format!(
                        "C++ shim dependency `{}` must declare descriptor.bindings",
                        package.name
                    ));
                }
            };
            let build = package.integration.build.as_ref().ok_or_else(|| {
                format!(
                    "C++ shim dependency `{}` must declare build.kind: cxx-shim",
                    package.name
                )
            })?;
            if build.kind != BuildKind::CxxShim {
                return Err(format!(
                    "C++ shim dependency `{}` declares build.kind: {}, expected cxx-shim",
                    package.name,
                    build.kind.as_str()
                ));
            }
            let binding = checked_package_file(
                &package.path,
                binding_path,
                None,
                &format!("C++ binding descriptor for `{}`", package.name),
            )?;
            let binding_json = std::fs::read_to_string(&binding).map_err(|error| {
                format!(
                    "cannot read C++ binding descriptor {}: {error}",
                    binding.display()
                )
            })?;
            let generated = crate::cxx_shim::generate(&binding_json).map_err(|error| {
                format!(
                    "invalid C++ binding descriptor for `{}`: {error}",
                    package.name
                )
            })?;
            let declared_headers = declared_headers
                .iter()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>();
            let binding_headers = generated
                .headers
                .iter()
                .map(String::as_str)
                .collect::<std::collections::BTreeSet<_>>();
            if declared_headers != binding_headers {
                return Err(format!(
                    "C++ shim dependency `{}` must list exactly the headers named in its binding descriptor",
                    package.name
                ));
            }
            for header in declared_headers {
                checked_package_file(
                    &package.path,
                    header,
                    None,
                    &format!("C++ header for `{}`", package.name),
                )?;
            }
            let generated_cpp = PathBuf::from(format!("{}_cxx_shim.cpp", package.name));
            let generated_nv = PathBuf::from(format!(
                "__noctivue_generated_{}_cxx_bindings.nv",
                crate::wasm_component::encode_identifier(&package.name)
            ));
            plan.module_sources.push((generated_nv, generated.noct));
            plan.cxx_sources.push(CxxSource {
                source: generated_cpp,
                include_root: package.path.clone(),
                generated: Some(generated.cpp),
            });
            for input in &build.inputs {
                if !matches!(
                    Path::new(input)
                        .extension()
                        .and_then(|extension| extension.to_str()),
                    Some("cc" | "cpp" | "cxx" | "C")
                ) {
                    return Err(format!(
                        "C++ shim build input `{input}` in `{}` is not a C++ source file",
                        package.name
                    ));
                }
                plan.cxx_sources.push(CxxSource {
                    source: checked_package_file(
                        &package.path,
                        input,
                        None,
                        &format!("C++ source for `{}`", package.name),
                    )?,
                    include_root: package.path.clone(),
                    generated: None,
                });
            }
        } else if package
            .integration
            .build
            .as_ref()
            .is_some_and(|build| build.kind == BuildKind::CxxShim)
        {
            return Err(format!(
                "C shim dependency `{}` cannot declare build.kind: cxx-shim",
                package.name
            ));
        }
    }
    if !plan.cxx_sources.is_empty() && !target.contains("msvc") {
        let runtime = if target.contains("apple") {
            "c++"
        } else {
            "stdc++"
        };
        if !plan.libraries.iter().any(|library| library == runtime) {
            plan.libraries.push(runtime.to_string());
        }
    }
    plan.runtime_files
        .sort_by(|left, right| left.name.cmp(&right.name));
    plan.search_paths.sort();
    plan.search_paths.dedup();
    Ok(plan)
}

pub(crate) fn materialize_generated_sources(
    plan: &mut NativeShimPlan,
    staging: &Path,
) -> Result<(), String> {
    for source in &mut plan.cxx_sources {
        let Some(contents) = source.generated.take() else {
            continue;
        };
        let path = staging.join(&source.source);
        std::fs::write(&path, contents).map_err(|error| {
            format!(
                "cannot write generated C++ shim {}: {error}",
                path.display()
            )
        })?;
        source.source = path;
    }
    Ok(())
}

fn host_target() -> Result<String, String> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = std::process::Command::new(&rustc)
        .arg("-vV")
        .output()
        .map_err(|error| format!("cannot query native target from rustc: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cannot query native target from rustc (exit {})",
            output.status
        ));
    }
    let version = String::from_utf8_lossy(&output.stdout);
    version
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(str::to_string)
        .ok_or_else(|| "rustc -vV did not report a host target".to_string())
}

fn registry_root(locked: &LockedPackage, store: &Store) -> Result<PathBuf, String> {
    let root = store.tree_path_for(locked).ok_or_else(|| {
        format!(
            "registry shim dependency `{}` has no valid content hash in the lockfile",
            locked.name
        )
    })?;
    store.verify_tree(locked).map_err(|error| {
        format!(
            "cannot use registry shim dependency `{}`: {error}",
            locked.name
        )
    })?;
    Ok(root)
}

fn select_optional_artifact<'a>(
    package: &'a PackageRoot,
    host: &str,
) -> Result<Option<&'a crate::manifest::TargetArtifact>, String> {
    let artifact = package
        .integration
        .artifacts
        .iter()
        .find(|artifact| artifact.target == host)
        .or_else(|| {
            package
                .integration
                .artifacts
                .iter()
                .find(|artifact| artifact.target == "any")
        });
    if artifact.is_none() && !package.integration.artifacts.is_empty() {
        return Err(format!(
            "shim dependency `{}` has no integration artifact for `{host}` or `any`",
            package.name
        ));
    }
    Ok(artifact)
}

fn checked_package_file(
    root: &Path,
    relative: &str,
    expected_hash: Option<&str>,
    description: &str,
) -> Result<PathBuf, String> {
    let relative_path = Path::new(relative);
    if relative_path.is_absolute()
        || relative_path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(format!(
            "{description} path `{relative}` is not package-relative"
        ));
    }
    let path = root.join(relative_path);
    let metadata = std::fs::symlink_metadata(&path)
        .map_err(|error| format!("{description} `{relative}` is unavailable: {error}"))?;
    if !metadata.file_type().is_file() {
        return Err(format!("{description} `{relative}` must be a regular file"));
    }
    let canonical_root = root
        .canonicalize()
        .map_err(|error| format!("cannot resolve package root {}: {error}", root.display()))?;
    let canonical_path = path
        .canonicalize()
        .map_err(|error| format!("cannot resolve {description} `{relative}`: {error}"))?;
    if !canonical_path.starts_with(&canonical_root) {
        return Err(format!(
            "{description} `{relative}` resolves outside the package root"
        ));
    }
    if let Some(expected) = expected_hash {
        let bytes = std::fs::read(&canonical_path)
            .map_err(|error| format!("cannot read {description} `{relative}`: {error}"))?;
        let actual = crate::registry::sha256_hex(&bytes);
        if actual != expected {
            return Err(format!(
                "{description} `{relative}` hash mismatch: expected {expected}, found {actual}"
            ));
        }
    }
    Ok(canonical_path)
}

fn checked_package_directory(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let relative_path = Path::new(relative);
    if relative_path.is_absolute()
        || relative_path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(format!(
            "link search path `{relative}` is not package-relative"
        ));
    }
    let path = root.join(relative_path);
    let metadata = std::fs::symlink_metadata(&path)
        .map_err(|error| format!("link search path `{relative}` is unavailable: {error}"))?;
    if !metadata.is_dir() {
        return Err(format!("link search path `{relative}` is not a directory"));
    }
    let canonical_root = root
        .canonicalize()
        .map_err(|error| format!("cannot resolve package root {}: {error}", root.display()))?;
    let canonical_path = path
        .canonicalize()
        .map_err(|error| format!("cannot resolve link search path `{relative}`: {error}"))?;
    if !canonical_path.starts_with(canonical_root) {
        return Err(format!(
            "link search path `{relative}` resolves outside the package root"
        ));
    }
    Ok(canonical_path)
}

fn add_runtime_file(
    package: &PackageRoot,
    sidecar: &RuntimeArtifact,
    names: &mut BTreeMap<String, PathBuf>,
    output: &mut Vec<RuntimeFile>,
) -> Result<(), String> {
    let source = checked_package_file(
        &package.path,
        &sidecar.path,
        sidecar.content.as_deref(),
        &format!("runtime artifact for `{}`", package.name),
    )?;
    add_runtime_source(&sidecar.name, source, names, output)
}

fn add_runtime_source(
    name: &str,
    source: PathBuf,
    names: &mut BTreeMap<String, PathBuf>,
    output: &mut Vec<RuntimeFile>,
) -> Result<(), String> {
    if let Some(previous) = names.insert(name.to_string(), source.clone()) {
        if previous != source {
            return Err(format!(
                "runtime artifact name `{}` is declared by multiple shim packages",
                name
            ));
        }
        return Ok(());
    }
    output.push(RuntimeFile {
        source,
        name: name.to_string(),
    });
    Ok(())
}

fn add_foreign_runtime_tree(
    package_root: &Path,
    runtime_root: &str,
    package_id: &str,
    names: &mut BTreeMap<String, PathBuf>,
    output: &mut Vec<RuntimeFile>,
) -> Result<(), String> {
    fn visit(
        root: &Path,
        directory: &Path,
        runtime_root: &str,
        package_id: &str,
        names: &mut BTreeMap<String, PathBuf>,
        output: &mut Vec<RuntimeFile>,
    ) -> Result<(), String> {
        let entries = std::fs::read_dir(directory).map_err(|error| {
            format!(
                "cannot enumerate foreign-runtime package `{package_id}` at {}: {error}",
                directory.display()
            )
        })?;
        for entry in entries {
            let entry = entry.map_err(|error| {
                format!("cannot read foreign-runtime package `{package_id}`: {error}")
            })?;
            let path = entry.path();
            let metadata = std::fs::symlink_metadata(&path).map_err(|error| {
                format!(
                    "cannot inspect foreign-runtime package file {}: {error}",
                    path.display()
                )
            })?;
            if metadata.file_type().is_symlink() {
                return Err(format!(
                    "foreign-runtime package `{package_id}` contains unsupported symlink {}",
                    path.display()
                ));
            }
            if metadata.is_dir() {
                visit(root, &path, runtime_root, package_id, names, output)?;
                continue;
            }
            if !metadata.is_file() {
                return Err(format!(
                    "foreign-runtime package `{package_id}` contains unsupported filesystem entry {}",
                    path.display()
                ));
            }
            let relative = path.strip_prefix(root).map_err(|error| {
                format!(
                    "foreign-runtime package file {} is outside package root: {error}",
                    path.display()
                )
            })?;
            let relative = relative
                .components()
                .map(|component| {
                    component.as_os_str().to_str().ok_or_else(|| {
                        format!("foreign-runtime package `{package_id}` contains a non-UTF-8 path")
                    })
                })
                .collect::<Result<Vec<_>, _>>()?
                .join("/");
            add_runtime_source(&format!("{runtime_root}/{relative}"), path, names, output)?;
        }
        Ok(())
    }

    visit(
        package_root,
        package_root,
        runtime_root,
        package_id,
        names,
        output,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "noctivue-package-shims-{}-{id}",
                std::process::id()
            ));
            std::fs::create_dir_all(&root).expect("create package shim fixture");
            Self(root)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: &Path, contents: &str) {
        std::fs::create_dir_all(path.parent().expect("file parent")).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    #[test]
    fn resolves_and_verifies_c_shim_link_artifact_and_runtime_sidecar() {
        let scratch = Scratch::new();
        let project = &scratch.0;
        let provider = project.join("deps").join("fast_lib");
        let artifact = b"static library fixture";
        std::fs::create_dir_all(provider.join("lib")).unwrap();
        std::fs::create_dir_all(provider.join("runtime")).unwrap();
        std::fs::write(provider.join("lib").join("fast.a"), artifact).unwrap();
        std::fs::write(provider.join("runtime").join("fast.dll"), b"dll fixture").unwrap();
        let artifact_hash = crate::registry::sha256_hex(artifact);
        write(
            &project.join("nestpkg.nvpm"),
            "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    fast_lib:\n        version: =1.0.0\n        tier: c-shim\n        path: deps/fast_lib\n",
        );
        write(
            &provider.join("nestpkg.nvpm"),
            &format!(
                "package:\n    name: fast_lib\n    version: 1.0.0\n    integration:\n        artifacts:\n            any:\n                path: lib/fast.a\n                content: {artifact_hash}\n                runtime:\n                    fast.dll: runtime/fast.dll\n        link:\n            libraries:\n                - systemlib\n            search_paths:\n                - lib\n"
            ),
        );
        let plan = prepare(project).expect("resolve the C shim package");
        assert_eq!(
            plan.link_files,
            vec![provider.join("lib").join("fast.a").canonicalize().unwrap()]
        );
        assert_eq!(
            plan.search_paths,
            vec![provider.join("lib").canonicalize().unwrap()]
        );
        assert_eq!(plan.libraries, vec!["systemlib"]);
        assert_eq!(plan.runtime_files.len(), 1);
        assert_eq!(plan.runtime_files[0].name, "fast.dll");
        assert_eq!(
            plan.runtime_files[0].source,
            provider
                .join("runtime")
                .join("fast.dll")
                .canonicalize()
                .unwrap()
        );

        std::fs::write(provider.join("lib").join("fast.a"), b"modified").unwrap();
        assert!(prepare(project)
            .expect_err("content drift must fail")
            .contains("hash mismatch"));
    }

    #[test]
    fn cxx_package_generates_declarations_and_compiles_only_declared_sources() {
        let scratch = Scratch::new();
        let project = &scratch.0;
        let provider = project.join("deps").join("greeter");
        write(
            &project.join("nestpkg.nvpm"),
            "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    greeter:\n        version: =1.0.0\n        tier: cxx-shim\n        path: deps/greeter\n",
        );
        write(
            &provider.join("nestpkg.nvpm"),
            "package:\n    name: greeter\n    version: 1.0.0\n    integration:\n        descriptor:\n            kind: c-headers\n            headers:\n                - include/greeter.hpp\n            bindings: bindings.json\n        build:\n            kind: cxx-shim\n            inputs:\n                - src/greeter.cpp\n",
        );
        write(
            &provider.join("bindings.json"),
            r#"{"version":1,"library":"greeter","headers":["include/greeter.hpp"],"functions":[{"name":"greet","cpp_name":"greeter::greet","returns":"i32"}]}"#,
        );
        write(
            &provider.join("include").join("greeter.hpp"),
            "#pragma once\n",
        );
        write(
            &provider.join("src").join("greeter.cpp"),
            "void unused() {}\n",
        );
        let mut plan = prepare(project).expect("resolve the C++ shim package");
        assert_eq!(plan.module_sources.len(), 1);
        assert_eq!(plan.cxx_sources.len(), 2);
        assert_eq!(
            plan.cxx_sources[1].source,
            provider
                .join("src")
                .join("greeter.cpp")
                .canonicalize()
                .unwrap()
        );
        assert!(plan.module_sources[0].1.contains("noct_cxx_greeter_greet"));
        let staging = project.join("staging");
        std::fs::create_dir_all(&staging).unwrap();
        materialize_generated_sources(&mut plan, &staging).unwrap();
        assert_eq!(
            plan.cxx_sources[0].source,
            staging.join("greeter_cxx_shim.cpp")
        );
        assert!(plan.cxx_sources[0].generated.is_none());
        let host = host_target().expect("query host target");
        if host.contains("msvc") {
            assert!(!plan.libraries.contains(&"stdc++".to_string()));
        } else {
            let runtime = if host.contains("apple") {
                "c++"
            } else {
                "stdc++"
            };
            assert!(plan.libraries.contains(&runtime.to_string()));
        }
    }

    #[test]
    fn foreign_runtime_package_requires_supported_node_and_valid_bindings() {
        let scratch = Scratch::new();
        let project = &scratch.0;
        let provider = project.join("deps").join("semver_js");
        write(
            &project.join("nestpkg.nvpm"),
            "package:\n    name: app\n    version: 1.0.0\ndependencies:\n    semver_js:\n        version: =7.7.2\n        tier: foreign-runtime\n        opt_in: true\n        path: deps/semver_js\n",
        );
        write(
            &provider.join("nestpkg.nvpm"),
            "package:\n    name: semver_js\n    version: 7.7.2\n    integration:\n        descriptor:\n            kind: foreign-runtime\n            runtime: node\n            version: 24.23.0\n            entrypoint: index.js\n            bindings: bindings.json\n",
        );
        write(&provider.join("index.js"), "module.exports = {};\n");
        write(
            &provider.join("bindings.json"),
            r#"{"version":1,"functions":[{"name":"valid","export":"valid","parameters":[{"name":"version","ty":"string"}],"returns":"bool"}]}"#,
        );

        prepare(project).expect("valid provider-owned bindings should be accepted");

        write(
            &provider.join("bindings.json"),
            r#"{"version":2,"functions":[{"name":"valid","export":"valid"}]}"#,
        );
        let error = prepare(project).expect_err("unknown bindings versions must fail");
        assert!(
            error.contains("unsupported foreign-runtime bindings version 2"),
            "unexpected error: {error}"
        );
    }
}
