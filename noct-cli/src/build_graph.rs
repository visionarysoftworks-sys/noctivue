use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

const CACHE_HEADER: &str = "NOCT_BUILD_GRAPH_V1";
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
pub(crate) struct BuildNode {
    pub id: String,
    pub label: String,
    pub dependencies: BTreeSet<String>,
    pub inputs: Vec<PathBuf>,
    pub fingerprint_material: Vec<u8>,
}

#[derive(Debug, Default)]
pub(crate) struct BuildGraph {
    nodes: BTreeMap<String, BuildNode>,
}

impl BuildGraph {
    pub fn add_node(
        &mut self,
        id: impl Into<String>,
        label: impl Into<String>,
        inputs: Vec<PathBuf>,
        fingerprint_material: Vec<u8>,
    ) -> Result<(), String> {
        let id = id.into();
        if id.is_empty() {
            return Err("build graph node id cannot be empty".to_string());
        }
        let node = BuildNode {
            id: id.clone(),
            label: label.into(),
            dependencies: BTreeSet::new(),
            inputs,
            fingerprint_material,
        };
        if self.nodes.contains_key(&id) {
            return Err(format!("duplicate build graph node `{id}`"));
        }
        self.nodes.insert(id, node);
        Ok(())
    }

    pub fn add_dependency(&mut self, node: &str, dependency: &str) -> Result<(), String> {
        if node == dependency {
            return Err(format!("build graph node `{node}` cannot depend on itself"));
        }
        if !self.nodes.contains_key(dependency) {
            return Err(format!(
                "build graph node `{node}` depends on missing node `{dependency}`"
            ));
        }
        let Some(node) = self.nodes.get_mut(node) else {
            return Err(format!("cannot add dependency to missing node `{node}`"));
        };
        node.dependencies.insert(dependency.to_string());
        Ok(())
    }

    pub fn topological_order(&self) -> Result<Vec<String>, String> {
        let mut indegree: BTreeMap<&str, usize> = self
            .nodes
            .iter()
            .map(|(id, node)| (id.as_str(), node.dependencies.len()))
            .collect();
        let mut dependents: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for node in self.nodes.values() {
            for dependency in &node.dependencies {
                if !self.nodes.contains_key(dependency) {
                    return Err(format!(
                        "build graph node `{}` depends on missing node `{dependency}`",
                        node.id
                    ));
                }
                dependents
                    .entry(dependency.as_str())
                    .or_default()
                    .push(node.id.as_str());
            }
        }
        for children in dependents.values_mut() {
            children.sort_unstable();
        }

        let mut ready: BTreeSet<&str> = indegree
            .iter()
            .filter_map(|(id, degree)| (*degree == 0).then_some(*id))
            .collect();
        let mut order = Vec::with_capacity(self.nodes.len());
        while let Some(id) = ready.iter().next().copied() {
            ready.remove(id);
            order.push(id.to_string());
            if let Some(children) = dependents.get(id) {
                for child in children {
                    let degree = indegree
                        .get_mut(child)
                        .expect("dependent node is in the graph");
                    *degree -= 1;
                    if *degree == 0 {
                        ready.insert(child);
                    }
                }
            }
        }
        if order.len() != self.nodes.len() {
            let cycle_nodes = indegree
                .iter()
                .filter_map(|(id, degree)| (*degree > 0).then_some(*id))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "build graph contains a dependency cycle involving: {cycle_nodes}"
            ));
        }
        Ok(order)
    }

    pub fn execute<F>(&self, project_root: &Path, mut action: F) -> i32
    where
        F: FnMut(&BuildNode) -> Result<Vec<PathBuf>, String>,
    {
        let order = match self.topological_order() {
            Ok(order) => order,
            Err(error) => {
                eprintln!("noct build: invalid build graph: {error}");
                return 1;
            }
        };
        let cache_root = match crate::artifacts::workspace_artifact_dir(project_root) {
            Ok(root) => root.join(".build-graph"),
            Err(error) => {
                eprintln!("noct build: cannot locate build graph cache: {error}");
                return 1;
            }
        };
        let mut outcomes: HashMap<String, Result<NodeOutcome, String>> = HashMap::new();
        let mut failed = false;

        for id in order {
            let node = &self.nodes[&id];
            let failed_dependency = node.dependencies.iter().find(|dependency| {
                outcomes
                    .get(*dependency)
                    .map_or(true, |outcome| outcome.is_err())
            });
            if let Some(dependency) = failed_dependency {
                let error = format!("blocked because dependency `{dependency}` did not build");
                eprintln!("noct build: `{}` {error}", node.label);
                outcomes.insert(id, Err(error));
                failed = true;
                continue;
            }

            let dependency_signatures = node
                .dependencies
                .iter()
                .filter_map(|dependency| {
                    outcomes
                        .get(dependency)
                        .and_then(|result| result.as_ref().ok())
                        .map(|outcome| (dependency.as_str(), outcome.signature.as_str()))
                })
                .collect::<Vec<_>>();
            let fingerprint = match node_fingerprint(node, &dependency_signatures) {
                Ok(fingerprint) => fingerprint,
                Err(error) => {
                    eprintln!("noct build: cannot fingerprint `{}`: {error}", node.label);
                    outcomes.insert(id, Err(error));
                    failed = true;
                    continue;
                }
            };

            match read_cached_outcome(&cache_root, project_root, node, &fingerprint) {
                Ok(Some(outcome)) => {
                    println!("Build graph: `{}` is up to date", node.label);
                    outcomes.insert(id, Ok(outcome));
                    continue;
                }
                Ok(None) => {}
                Err(error) => {
                    eprintln!(
                        "noct build: cannot read build cache for `{}`: {error}",
                        node.label
                    );
                    outcomes.insert(id, Err(error));
                    failed = true;
                    continue;
                }
            }

            println!("Building {}", node.label);
            let outputs = match action(node) {
                Ok(outputs) => outputs,
                Err(error) => {
                    eprintln!("noct build: `{}` failed: {error}", node.label);
                    outcomes.insert(id, Err(error));
                    failed = true;
                    continue;
                }
            };
            let outcome = match make_outcome(project_root, &fingerprint, outputs) {
                Ok(outcome) => outcome,
                Err(error) => {
                    eprintln!(
                        "noct build: `{}` produced invalid outputs: {error}",
                        node.label
                    );
                    outcomes.insert(id, Err(error));
                    failed = true;
                    continue;
                }
            };
            if let Err(error) =
                write_cached_outcome(&cache_root, project_root, node, &fingerprint, &outcome)
            {
                eprintln!(
                    "noct build: cannot record build cache for `{}`: {error}",
                    node.label
                );
                outcomes.insert(id, Err(error));
                failed = true;
                continue;
            }
            outcomes.insert(id, Ok(outcome));
        }

        if failed {
            1
        } else {
            0
        }
    }
}

#[derive(Debug)]
struct NodeOutcome {
    signature: String,
    outputs: Vec<(PathBuf, String)>,
    cacheable: bool,
}

fn node_fingerprint(
    node: &BuildNode,
    dependency_signatures: &[(&str, &str)],
) -> Result<String, String> {
    let mut material = Vec::new();
    append_bytes(&mut material, node.id.as_bytes());
    append_bytes(&mut material, &node.fingerprint_material);

    let mut inputs = node.inputs.clone();
    inputs.sort();
    inputs.dedup();
    for path in inputs {
        let metadata = fs::metadata(&path)
            .map_err(|error| format!("cannot inspect input {}: {error}", path.display()))?;
        if !metadata.file_type().is_file() {
            return Err(format!("input {} is not a regular file", path.display()));
        }
        let bytes = fs::read(&path)
            .map_err(|error| format!("cannot read input {}: {error}", path.display()))?;
        append_bytes(&mut material, path.to_string_lossy().as_bytes());
        append_bytes(
            &mut material,
            crate::registry::sha256_hex(&bytes).as_bytes(),
        );
    }
    for (dependency, signature) in dependency_signatures {
        append_bytes(&mut material, dependency.as_bytes());
        append_bytes(&mut material, signature.as_bytes());
    }
    Ok(crate::registry::sha256_hex(&material))
}

fn make_outcome(
    project_root: &Path,
    fingerprint: &str,
    outputs: Vec<PathBuf>,
) -> Result<NodeOutcome, String> {
    let root = project_root
        .canonicalize()
        .map_err(|error| format!("cannot resolve project root: {error}"))?;
    let mut checked_outputs = Vec::new();
    for output in outputs {
        let metadata = fs::symlink_metadata(&output)
            .map_err(|error| format!("cannot inspect output {}: {error}", output.display()))?;
        if !metadata.file_type().is_file() {
            return Err(format!("output {} is not a regular file", output.display()));
        }
        let canonical = output
            .canonicalize()
            .map_err(|error| format!("cannot resolve output {}: {error}", output.display()))?;
        let cacheable = canonical.starts_with(&root);
        let bytes = fs::read(&canonical)
            .map_err(|error| format!("cannot read output {}: {error}", canonical.display()))?;
        checked_outputs.push((canonical, crate::registry::sha256_hex(&bytes), cacheable));
    }
    checked_outputs.sort_by(|left, right| left.0.cmp(&right.0));
    checked_outputs.dedup_by(|left, right| left.0 == right.0);
    if checked_outputs.is_empty() {
        return Ok(NodeOutcome {
            signature: fingerprint.to_string(),
            outputs: Vec::new(),
            cacheable: false,
        });
    }
    let cacheable = checked_outputs.iter().all(|(_, _, cacheable)| *cacheable);
    let mut signature_material = Vec::new();
    append_bytes(&mut signature_material, fingerprint.as_bytes());
    for (path, hash, _) in &checked_outputs {
        append_bytes(&mut signature_material, path.to_string_lossy().as_bytes());
        append_bytes(&mut signature_material, hash.as_bytes());
    }
    Ok(NodeOutcome {
        signature: crate::registry::sha256_hex(&signature_material),
        outputs: checked_outputs
            .into_iter()
            .map(|(path, hash, _)| (path, hash))
            .collect(),
        cacheable,
    })
}

fn read_cached_outcome(
    cache_root: &Path,
    project_root: &Path,
    node: &BuildNode,
    fingerprint: &str,
) -> Result<Option<NodeOutcome>, String> {
    let project_root = project_root
        .canonicalize()
        .map_err(|error| format!("cannot resolve project root: {error}"))?;
    let cache_path = cache_path(cache_root, node, fingerprint);
    let contents = match fs::read_to_string(&cache_path) {
        Ok(contents) => contents,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!("cannot read {}: {error}", cache_path.display()));
        }
    };
    let mut lines = contents.lines();
    if lines.next() != Some(CACHE_HEADER) || lines.next() != Some(fingerprint) {
        return Ok(None);
    }
    let mut outputs = Vec::new();
    for line in lines {
        let Some((encoded_path, expected_hash)) = line.split_once('\t') else {
            return Ok(None);
        };
        let Some(relative) = decode_path(encoded_path) else {
            return Ok(None);
        };
        let relative_path = Path::new(&relative);
        if relative_path.is_absolute()
            || relative_path
                .components()
                .any(|component| !matches!(component, Component::Normal(_)))
        {
            return Ok(None);
        }
        let path = project_root.join(relative_path);
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_file() => metadata,
            _ => return Ok(None),
        };
        let _ = metadata;
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => return Ok(None),
        };
        let actual_hash = crate::registry::sha256_hex(&bytes);
        if actual_hash != expected_hash {
            return Ok(None);
        }
        outputs.push((path, actual_hash));
    }
    if outputs.is_empty() {
        return Ok(None);
    }
    let outcome = make_outcome_from_hashes(fingerprint, outputs);
    Ok(Some(outcome))
}

fn make_outcome_from_hashes(fingerprint: &str, outputs: Vec<(PathBuf, String)>) -> NodeOutcome {
    let mut signature_material = Vec::new();
    append_bytes(&mut signature_material, fingerprint.as_bytes());
    for (path, hash) in &outputs {
        append_bytes(&mut signature_material, path.to_string_lossy().as_bytes());
        append_bytes(&mut signature_material, hash.as_bytes());
    }
    NodeOutcome {
        signature: crate::registry::sha256_hex(&signature_material),
        outputs,
        cacheable: true,
    }
}

fn write_cached_outcome(
    cache_root: &Path,
    project_root: &Path,
    node: &BuildNode,
    fingerprint: &str,
    outcome: &NodeOutcome,
) -> Result<(), String> {
    if !outcome.cacheable || outcome.outputs.is_empty() {
        return Ok(());
    }
    let project_root = project_root
        .canonicalize()
        .map_err(|error| format!("cannot resolve project root: {error}"))?;
    fs::create_dir_all(cache_root)
        .map_err(|error| format!("cannot create {}: {error}", cache_root.display()))?;
    let mut contents = format!("{CACHE_HEADER}\n{fingerprint}\n");
    for (path, hash) in &outcome.outputs {
        let relative = path
            .strip_prefix(&project_root)
            .map_err(|_| format!("output {} is outside the project root", path.display()))?;
        let relative = relative
            .to_str()
            .ok_or_else(|| format!("output path {} is not valid UTF-8", path.display()))?
            .replace('\\', "/");
        contents.push_str(&encode_path(&relative));
        contents.push('\t');
        contents.push_str(hash);
        contents.push('\n');
    }
    let destination = cache_path(cache_root, node, fingerprint);
    let temporary = destination.with_extension(format!(
        "tmp-{}-{}",
        std::process::id(),
        TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    {
        let mut file = fs::File::create(&temporary)
            .map_err(|error| format!("cannot create {}: {error}", temporary.display()))?;
        file.write_all(contents.as_bytes())
            .map_err(|error| format!("cannot write {}: {error}", temporary.display()))?;
        file.sync_all()
            .map_err(|error| format!("cannot flush {}: {error}", temporary.display()))?;
    }
    if destination.exists() {
        fs::remove_file(&destination)
            .map_err(|error| format!("cannot replace {}: {error}", destination.display()))?;
    }
    fs::rename(&temporary, &destination).map_err(|error| {
        format!(
            "cannot move {} to {}: {error}",
            temporary.display(),
            destination.display()
        )
    })?;
    Ok(())
}

fn cache_path(cache_root: &Path, node: &BuildNode, fingerprint: &str) -> PathBuf {
    let node_hash = crate::registry::sha256_hex(node.id.as_bytes())
        .trim_start_matches("sha256:")
        .to_string();
    cache_root.join(format!(
        "{node_hash}-{}.state",
        fingerprint.trim_start_matches("sha256:")
    ))
}

fn append_bytes(buffer: &mut Vec<u8>, bytes: &[u8]) {
    buffer.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    buffer.extend_from_slice(bytes);
}

fn encode_path(path: &str) -> String {
    let mut output = String::with_capacity(path.len() * 2);
    for byte in path.as_bytes() {
        output.push_str(&format!("{byte:02x}"));
    }
    output
}

fn decode_path(encoded: &str) -> Option<String> {
    if encoded.len() % 2 != 0 {
        return None;
    }
    let mut bytes = Vec::with_capacity(encoded.len() / 2);
    for pair in encoded.as_bytes().chunks_exact(2) {
        let digits = std::str::from_utf8(pair).ok()?;
        bytes.push(u8::from_str_radix(digits, 16).ok()?);
    }
    String::from_utf8(bytes).ok()
}

pub(crate) fn collect_tree_files(root: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    let mut visited_directories = HashSet::new();
    while let Some(directory) = pending.pop() {
        let canonical = directory.canonicalize().map_err(|error| {
            format!(
                "cannot resolve input directory {}: {error}",
                directory.display()
            )
        })?;
        if !visited_directories.insert(canonical) {
            continue;
        }
        let mut entries = fs::read_dir(&directory)
            .map_err(|error| {
                format!(
                    "cannot list input directory {}: {error}",
                    directory.display()
                )
            })?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| {
                format!(
                    "cannot read input directory {}: {error}",
                    directory.display()
                )
            })?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let name = entry.file_name();
            if name == ".noct" || name == "target" || name == ".git" {
                continue;
            }
            let metadata = fs::metadata(&path)
                .map_err(|error| format!("cannot inspect input {}: {error}", path.display()))?;
            if metadata.is_dir() {
                pending.push(path);
            } else if metadata.is_file() {
                files.push(path);
            }
        }
    }
    files.sort();
    files.dedup();
    Ok(files)
}

pub(crate) fn collect_build_inputs(
    project: &Path,
    additional_roots: &[PathBuf],
) -> Result<Vec<PathBuf>, String> {
    let mut files = collect_tree_files(project)?;
    for root in additional_roots {
        if !root.exists() {
            return Err(format!("build input {} does not exist", root.display()));
        }
        if root.is_dir() {
            files.extend(collect_tree_files(root)?);
        } else if root.is_file() {
            files.push(root.clone());
        }
    }
    if let Ok(executable) = std::env::current_exe() {
        files.push(executable);
    }
    let runtime_native = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("runtime-native");
    if runtime_native.exists() {
        files.extend(collect_tree_files(&runtime_native)?);
    }
    files.sort();
    files.dedup();
    Ok(files)
}

pub(crate) fn build_fingerprint_material(args: &[String]) -> Vec<u8> {
    let mut material = Vec::new();
    for arg in args {
        append_bytes(&mut material, arg.as_bytes());
    }
    for variable in [
        "CARGO",
        "CARGO_HOME",
        "CARGO_TARGET_DIR",
        "NOCT_BUILD_CACHE",
        "RUSTC",
        "RUSTFLAGS",
        "CARGO_ENCODED_RUSTFLAGS",
        "CC",
        "CXX",
        "AR",
        "CL",
        "LINKER",
        "PATH",
    ] {
        append_bytes(
            &mut material,
            std::env::var(variable).unwrap_or_default().as_bytes(),
        );
    }
    for tool in [
        std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string()),
        std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_string()),
    ] {
        let result = Command::new(&tool).arg("--version").output();
        match result {
            Ok(output) => {
                append_bytes(&mut material, tool.as_bytes());
                append_bytes(&mut material, &output.stdout);
                append_bytes(&mut material, &output.stderr);
                append_bytes(
                    &mut material,
                    output.status.code().unwrap_or(-1).to_string().as_bytes(),
                );
            }
            Err(error) => {
                append_bytes(&mut material, tool.as_bytes());
                append_bytes(&mut material, error.to_string().as_bytes());
            }
        }
    }
    material
}

pub(crate) fn run_single(args: &[String]) -> i32 {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return crate::cmd_build::run(args);
    }
    let cwd = match std::env::current_dir() {
        Ok(cwd) => cwd,
        Err(error) => {
            eprintln!("noct build: cannot determine project directory: {error}");
            return 1;
        }
    };
    if let Err(error) = crate::cmd_build::validate_package_args(args) {
        eprintln!("noct build: {error}");
        return 1;
    }
    let project_root = match crate::workspace::artifact_root(&cwd) {
        Ok(root) => root,
        Err(error) => {
            eprintln!("noct build: cannot resolve project root: {error}");
            return 1;
        }
    };
    let id = format!("package:{}", cwd.to_string_lossy());
    let dependency_roots = match crate::cmd_run::path_dependency_roots() {
        Ok(roots) => roots,
        Err(error) => {
            eprintln!("noct build: cannot collect dependency inputs: {error}");
            return 1;
        }
    };
    let mut inputs = match collect_build_inputs(&cwd, &dependency_roots) {
        Ok(inputs) => inputs,
        Err(error) => {
            eprintln!("noct build: cannot collect build inputs: {error}");
            return 1;
        }
    };
    for arg in args {
        let path = Path::new(arg);
        if path.extension().is_some_and(|extension| extension == "nv") {
            let path = if path.is_absolute() {
                path.to_path_buf()
            } else {
                cwd.join(path)
            };
            if path.is_file() {
                inputs.push(path);
            }
        }
    }
    inputs.sort();
    inputs.dedup();
    let mut graph = BuildGraph::default();
    if let Err(error) = graph.add_node(
        id,
        "package".to_string(),
        inputs,
        build_fingerprint_material(args),
    ) {
        eprintln!("noct build: cannot plan build: {error}");
        return 1;
    }
    graph.execute(&project_root, |_| run_build_child(&cwd, args))
}

pub(crate) fn run_build_child(directory: &Path, args: &[String]) -> Result<Vec<PathBuf>, String> {
    let executable = std::env::current_exe()
        .map_err(|error| format!("cannot locate the CLI executable: {error}"))?;
    let output = Command::new(executable)
        .arg("build")
        .args(args)
        .current_dir(directory)
        .env("NOCT_BUILD_GRAPH_WORKER", "1")
        .output()
        .map_err(|error| format!("cannot start member build: {error}"))?;
    std::io::stdout()
        .write_all(&output.stdout)
        .map_err(|error| format!("cannot forward build stdout: {error}"))?;
    std::io::stderr()
        .write_all(&output.stderr)
        .map_err(|error| format!("cannot forward build stderr: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "command exited with {}",
            output
                .status
                .code()
                .map(|code| code.to_string())
                .unwrap_or_else(|| "no status code".to_string())
        ));
    }
    Ok(reported_outputs(&output.stdout, directory))
}

fn reported_outputs(stdout: &[u8], directory: &Path) -> Vec<PathBuf> {
    let Ok(stdout) = std::str::from_utf8(stdout) else {
        return Vec::new();
    };
    let mut outputs = Vec::new();
    for line in stdout.lines() {
        let reported = if let Some(path) = line.strip_prefix("wrote ") {
            Some(path)
        } else if let Some(path) = line.strip_prefix("copied runtime artifact ") {
            Some(path)
        } else if let Some(line) = line.strip_prefix("Built ") {
            let line = line
                .strip_prefix("Android APK ")
                .or_else(|| line.strip_prefix("Android AAB "))
                .unwrap_or(line);
            line.rfind(" (")
                .filter(|_| line.ends_with(" bytes)"))
                .map(|start| &line[..start])
        } else {
            None
        };
        if let Some(path) = reported {
            let path = PathBuf::from(path);
            outputs.push(if path.is_absolute() {
                path
            } else {
                directory.join(path)
            });
        }
    }
    outputs
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn scratch() -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "noct-build-graph-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    fn node(graph: &mut BuildGraph, id: &str) {
        graph
            .add_node(id, id, Vec::new(), Vec::new())
            .expect("add node");
    }

    #[test]
    fn build_output_collection_includes_runtime_sidecars() {
        let root = scratch();
        let output = root.join("libhelper.dll");
        let stdout = format!(
            "Built app.exe (12 bytes)\ncopied runtime artifact {}\n",
            output.display()
        );
        assert_eq!(
            reported_outputs(stdout.as_bytes(), &root),
            vec![root.join("app.exe"), output]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn build_output_collection_accepts_android_apk_label() {
        let root = scratch();
        let apk = root.join("app.apk");
        let stdout = format!("Built Android APK {} (12 bytes)\n", apk.display());
        assert_eq!(reported_outputs(stdout.as_bytes(), &root), vec![apk]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn build_output_collection_accepts_android_aab_label() {
        let root = scratch();
        let aab = root.join("app.aab");
        let stdout = format!("Built Android AAB {} (12 bytes)\n", aab.display());
        assert_eq!(reported_outputs(stdout.as_bytes(), &root), vec![aab]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn orders_dependencies_deterministically_and_rejects_cycles() {
        let mut graph = BuildGraph::default();
        node(&mut graph, "app");
        node(&mut graph, "z_core");
        node(&mut graph, "a_core");
        graph.add_dependency("app", "z_core").unwrap();
        graph.add_dependency("app", "a_core").unwrap();
        assert_eq!(
            graph.topological_order().unwrap(),
            vec!["a_core", "z_core", "app"]
        );

        graph.add_dependency("a_core", "app").unwrap();
        assert!(graph
            .topological_order()
            .unwrap_err()
            .contains("dependency cycle"));
    }

    #[test]
    fn cache_rebuilds_after_input_or_output_changes() {
        let root = scratch();
        let source = root.join("main.nv");
        let output = root.join("app.exe");
        fs::write(&source, "main():\n    1\n").unwrap();
        let mut graph = BuildGraph::default();
        graph
            .add_node(
                "app",
                "package `app`",
                vec![source.clone()],
                b"debug".to_vec(),
            )
            .unwrap();
        let builds = std::cell::Cell::new(0);
        let run = |_: &BuildNode| {
            builds.set(builds.get() + 1);
            fs::write(&output, format!("build {}", builds.get())).unwrap();
            Ok(vec![output.clone()])
        };

        assert_eq!(graph.execute(&root, run), 0);
        assert_eq!(builds.get(), 1);
        assert_eq!(
            graph.execute(&root, |_: &BuildNode| {
                builds.set(builds.get() + 1);
                fs::write(&output, format!("build {}", builds.get())).unwrap();
                Ok(vec![output.clone()])
            }),
            0
        );
        assert_eq!(builds.get(), 1);

        fs::write(&source, "main():\n    2\n").unwrap();
        assert_eq!(
            graph.execute(&root, |_: &BuildNode| {
                builds.set(builds.get() + 1);
                fs::write(&output, format!("build {}", builds.get())).unwrap();
                Ok(vec![output.clone()])
            }),
            0
        );
        assert_eq!(builds.get(), 2);

        fs::remove_file(&output).unwrap();
        assert_eq!(
            graph.execute(&root, |_: &BuildNode| {
                builds.set(builds.get() + 1);
                fs::write(&output, format!("build {}", builds.get())).unwrap();
                Ok(vec![output.clone()])
            }),
            0
        );
        assert_eq!(builds.get(), 3);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_nodes_block_dependents_but_not_independent_work() {
        let root = scratch();
        let mut graph = BuildGraph::default();
        node(&mut graph, "app");
        node(&mut graph, "core");
        node(&mut graph, "standalone");
        graph.add_dependency("app", "core").unwrap();
        let ran = std::cell::RefCell::new(Vec::new());
        let status = graph.execute(&root, |node| {
            ran.borrow_mut().push(node.id.clone());
            if node.id == "core" {
                Err("fixture failure".to_string())
            } else {
                Ok(Vec::new())
            }
        });
        assert_eq!(status, 1);
        assert_eq!(&*ran.borrow(), &["core", "standalone"]);
        fs::remove_dir_all(root).unwrap();
    }
}
