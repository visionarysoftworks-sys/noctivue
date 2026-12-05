use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

const WORKSPACE_FILE: &str = "nestpkg.workspace";
const PACKAGE_FILE: &str = "nestpkg.nvpm";

#[derive(Debug, Clone)]
struct Member {
    name: String,
    path: PathBuf,
    manifest: crate::manifest::Manifest,
}

#[derive(Debug)]
struct Workspace {
    root: PathBuf,
    members: Vec<Member>,
    dependencies: HashMap<String, crate::manifest::Dependency>,
}

/// Routes workspace-root commands before the single-package command handlers.
/// A member directory is deliberately left to the existing handlers.
pub fn dispatch(command: &str, args: &[String]) -> Option<i32> {
    let cwd = match std::env::current_dir() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("noct: cannot determine current directory: {error}");
            return Some(1);
        }
    };
    let workspace = match discover(&cwd) {
        Ok(Some(workspace)) => workspace,
        Ok(None) => return None,
        Err(error) => {
            eprintln!("noct: {error}");
            return Some(1);
        }
    };
    if canonical(&cwd) != canonical(&workspace.root) {
        return None;
    }
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return None;
    }

    match command {
        "build" | "run" | "test" | "add" => {
            let selection = match parse_selection(command, args) {
                Ok(result) => result,
                Err(error) => {
                    eprintln!("noct {command}: {error}");
                    return Some(1);
                }
            };
            if command == "run" || command == "add" {
                let Some(name) = selection.package.as_deref() else {
                    if command == "run" {
                        eprintln!(
                            "noct run: select one entry point with `--package <name>`\n{}",
                            available_members(&workspace)
                        );
                    } else {
                        eprintln!("noct add: select a member with `--package <name>`");
                    }
                    return Some(1);
                };
                let Some(member) = workspace.members.iter().find(|member| member.name == name)
                else {
                    eprintln!(
                        "noct {command}: no workspace member named `{name}`\n{}",
                        available_members(&workspace)
                    );
                    return Some(1);
                };
                Some(run_in_member(command, &member.path, &selection.forwarded))
            } else if command == "build" {
                let members = match selected_members(&workspace, &selection) {
                    Ok(members) => members,
                    Err(error) => {
                        eprintln!("noct build: {error}");
                        return Some(1);
                    }
                };
                let ordered = match topological_members(&workspace, &members, false) {
                    Ok(members) => members,
                    Err(error) => {
                        eprintln!("noct build: {error}");
                        return Some(1);
                    }
                };
                Some(run_member_builds(&ordered, &selection.forwarded))
            } else {
                let members = match selected_members(&workspace, &selection) {
                    Ok(members) => members,
                    Err(error) => {
                        eprintln!("noct test: {error}");
                        return Some(1);
                    }
                };
                let ordered = match topological_members(&workspace, &members, true) {
                    Ok(members) => members,
                    Err(error) => {
                        eprintln!("noct test: {error}");
                        return Some(1);
                    }
                };
                Some(run_member_tests(&ordered, &selection.forwarded))
            }
        }
        _ => None,
    }
}

struct Selection {
    package: Option<String>,
    excluded: HashSet<String>,
    forwarded: Vec<String>,
}

fn parse_selection(command: &str, args: &[String]) -> Result<Selection, String> {
    let mut package = None;
    let mut excluded = HashSet::new();
    let mut forwarded = Vec::with_capacity(args.len());
    let mut workspace_flag = false;
    let mut iter = args.iter().peekable();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--package" => {
                let name = iter
                    .next()
                    .ok_or_else(|| "--package needs a member name".to_string())?;
                if package.replace(name.clone()).is_some() {
                    return Err("--package may be specified only once".to_string());
                }
            }
            "--exclude" => {
                let name = iter
                    .next()
                    .ok_or_else(|| "--exclude needs a member name".to_string())?;
                if !excluded.insert(name.clone()) {
                    return Err(format!("member `{name}` is excluded more than once"));
                }
            }
            "--workspace" => workspace_flag = true,
            _ if arg.starts_with("--exclude=") => {
                let name = arg.trim_start_matches("--exclude=");
                if name.is_empty() {
                    return Err("--exclude needs a member name".to_string());
                }
                if !excluded.insert(name.to_string()) {
                    return Err(format!("member `{name}` is excluded more than once"));
                }
            }
            _ => forwarded.push(arg.clone()),
        }
    }
    if workspace_flag && package.is_some() {
        return Err("--workspace cannot be combined with --package".to_string());
    }
    if !excluded.is_empty() && !matches!(command, "build" | "test") {
        return Err("--exclude is only supported by workspace build and test".to_string());
    }
    if workspace_flag && !matches!(command, "build" | "test") {
        return Err("--workspace is only supported by workspace build and test".to_string());
    }
    Ok(Selection {
        package,
        excluded,
        forwarded,
    })
}

fn selected_members<'a>(
    workspace: &'a Workspace,
    selection: &Selection,
) -> Result<Vec<&'a Member>, String> {
    for name in &selection.excluded {
        if !workspace.members.iter().any(|member| &member.name == name) {
            return Err(format!(
                "unknown excluded member `{name}`\n{}",
                available_members(workspace)
            ));
        }
    }
    let candidates: Vec<&Member> = match selection.package.as_deref() {
        Some(name) => vec![workspace
            .members
            .iter()
            .find(|member| member.name == name)
            .ok_or_else(|| {
                format!(
                    "no workspace member named `{name}`\n{}",
                    available_members(workspace)
                )
            })?],
        None => workspace.members.iter().collect(),
    };
    let members: Vec<&Member> = candidates
        .into_iter()
        .filter(|member| !selection.excluded.contains(&member.name))
        .collect();
    if members.is_empty() {
        return Err("selection contains no workspace members".to_string());
    }
    Ok(members)
}

fn available_members(workspace: &Workspace) -> String {
    format!(
        "Available workspace members: {}",
        workspace
            .members
            .iter()
            .map(|member| member.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn topological_members<'a>(
    workspace: &'a Workspace,
    selected: &[&'a Member],
    include_dev: bool,
) -> Result<Vec<&'a Member>, String> {
    let selected_paths: HashSet<PathBuf> =
        selected.iter().map(|member| member.path.clone()).collect();
    let mut state: HashMap<&str, u8> = HashMap::new();
    let mut stack: Vec<&str> = Vec::new();
    let mut ordered = Vec::with_capacity(selected.len());
    for member in selected {
        visit_member(
            workspace,
            member,
            &selected_paths,
            include_dev,
            &mut state,
            &mut stack,
            &mut ordered,
        )?;
    }
    Ok(ordered)
}

fn visit_member<'a>(
    workspace: &'a Workspace,
    member: &'a Member,
    selected_paths: &HashSet<PathBuf>,
    include_dev: bool,
    state: &mut HashMap<&'a str, u8>,
    stack: &mut Vec<&'a str>,
    ordered: &mut Vec<&'a Member>,
) -> Result<(), String> {
    match state.get(member.name.as_str()).copied().unwrap_or(0) {
        2 => return Ok(()),
        1 => {
            let start = stack
                .iter()
                .position(|name| *name == member.name.as_str())
                .unwrap_or(0);
            let mut cycle = stack[start..].to_vec();
            cycle.push(&member.name);
            return Err(format!(
                "workspace member dependency cycle: {}",
                cycle.join(" -> ")
            ));
        }
        _ => {}
    }
    state.insert(member.name.as_str(), 1);
    stack.push(member.name.as_str());

    let dependencies = member.manifest.dependencies.iter().chain(
        include_dev
            .then_some(member.manifest.dev_dependencies.iter())
            .into_iter()
            .flatten(),
    );
    let mut dependency_members: Vec<&Member> = dependencies
        .filter_map(|dependency| {
            let crate::manifest::Source::Path(path) = &dependency.source else {
                return None;
            };
            let target = canonical(&member.path.join(path));
            workspace.members.iter().find(|candidate| {
                candidate.path.as_path() == target.as_path() && selected_paths.contains(&target)
            })
        })
        .collect();
    dependency_members.sort_by(|left, right| left.name.cmp(&right.name));
    dependency_members.dedup_by(|left, right| left.path == right.path);
    for dependency in dependency_members {
        visit_member(
            workspace,
            dependency,
            selected_paths,
            include_dev,
            state,
            stack,
            ordered,
        )?;
    }

    stack.pop();
    state.insert(member.name.as_str(), 2);
    ordered.push(member);
    Ok(())
}

fn run_member_builds(members: &[&Member], args: &[String]) -> i32 {
    let mut failures = 0;
    for member in members {
        println!("Building workspace member `{}`", member.name);
        if run_in_member("build", &member.path, args) != 0 {
            failures += 1;
        }
    }
    if failures == 0 {
        0
    } else {
        1
    }
}

fn run_in_member(command: &str, member: &Path, args: &[String]) -> i32 {
    if let Err(error) = std::io::stdout().flush() {
        eprintln!("noct {command}: cannot flush workspace output: {error}");
        return 1;
    }
    let executable = match std::env::current_exe() {
        Ok(path) => path,
        Err(error) => {
            eprintln!("noct {command}: cannot locate the CLI executable: {error}");
            return 1;
        }
    };
    match Command::new(executable)
        .arg(command)
        .args(args)
        .current_dir(member)
        .status()
    {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            eprintln!("noct {command}: cannot start member command: {error}");
            1
        }
    }
}

fn run_member_tests(members: &[&Member], args: &[String]) -> i32 {
    let mut failures = 0;
    for member in members {
        println!("Testing workspace member `{}`", member.name);
        if run_in_member("test", &member.path, args) != 0 {
            failures += 1;
        }
    }
    if failures == 0 {
        0
    } else {
        1
    }
}

fn discover(start: &Path) -> Result<Option<Workspace>, String> {
    let mut directory = Some(start);
    while let Some(path) = directory {
        let manifest = path.join(WORKSPACE_FILE);
        if manifest.is_file() {
            return load_workspace(path, &manifest).map(Some);
        }
        directory = path.parent();
    }
    Ok(None)
}

fn load_workspace(root: &Path, manifest_path: &Path) -> Result<Workspace, String> {
    if root.join(PACKAGE_FILE).exists() {
        return Err(format!(
            "{} cannot also contain {PACKAGE_FILE}; workspace roots are virtual",
            root.display()
        ));
    }
    let text = fs::read_to_string(manifest_path)
        .map_err(|error| format!("cannot read {}: {error}", manifest_path.display()))?;
    let (member_paths, dependencies) = parse_workspace(&text)?;
    if member_paths.is_empty() {
        return Err(format!(
            "{} must declare at least one member",
            manifest_path.display()
        ));
    }

    let mut members = Vec::with_capacity(member_paths.len());
    let mut names = HashSet::new();
    let mut paths = HashSet::new();
    for relative in member_paths {
        let member_path = root.join(&relative);
        let canonical_path = member_path
            .canonicalize()
            .map_err(|error| format!("workspace member `{}`: {error}", relative.display()))?;
        if !canonical_path.starts_with(canonical(root)) {
            return Err(format!(
                "workspace member `{}` resolves outside the workspace root",
                relative.display()
            ));
        }
        if !paths.insert(canonical_path.clone()) {
            return Err(format!(
                "workspace member `{}` is listed more than once",
                relative.display()
            ));
        }
        let package_path = member_path.join(PACKAGE_FILE);
        let package_text = fs::read_to_string(&package_path).map_err(|error| {
            format!(
                "workspace member `{}`: cannot read {PACKAGE_FILE}: {error}",
                relative.display()
            )
        })?;
        let expanded = expand_member_manifest(
            &package_text,
            &dependencies,
            &canonical(root),
            &canonical_path,
        )?;
        let package = crate::manifest::parse_manifest(&expanded).map_err(|error| {
            format!(
                "workspace member `{}` has an invalid {PACKAGE_FILE}: {error}",
                relative.display()
            )
        })?;
        if !names.insert(package.package.name.clone()) {
            return Err(format!(
                "workspace has more than one member named `{}`",
                package.package.name
            ));
        }
        members.push(Member {
            name: package.package.name.clone(),
            path: canonical_path,
            manifest: package,
        });
    }
    members.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(Workspace {
        root: canonical(root),
        members,
        dependencies,
    })
}

fn parse_workspace(
    text: &str,
) -> Result<(Vec<PathBuf>, HashMap<String, crate::manifest::Dependency>), String> {
    let mut lines = text.lines().enumerate();
    let (line, header) = lines
        .next()
        .ok_or_else(|| "empty workspace manifest".to_string())?;
    if header.trim() != "workspace:" {
        return Err(format!(
            "nestpkg.workspace:{}: expected `workspace:`",
            line + 1
        ));
    }
    let mut members = Vec::new();
    let mut dependency_lines = Vec::new();
    let mut sections = HashSet::new();
    let mut section: Option<&str> = None;
    for (line, raw) in lines {
        let content = raw.split('#').next().unwrap_or("").trim();
        if content.is_empty() {
            continue;
        }
        if raw.starts_with("    ") && !raw.starts_with("        ") {
            let key = raw.trim();
            let key = key.strip_suffix(':').ok_or_else(|| {
                format!(
                    "nestpkg.workspace:{}: expected a workspace section",
                    line + 1
                )
            })?;
            if !matches!(key, "members" | "dependencies") {
                return Err(format!(
                    "nestpkg.workspace:{}: unknown workspace section `{key}`",
                    line + 1
                ));
            }
            if !sections.insert(key.to_string()) {
                return Err(format!(
                    "nestpkg.workspace:{}: duplicate `{key}:` section",
                    line + 1
                ));
            }
            section = Some(if key == "members" {
                "members"
            } else {
                "dependencies"
            });
            continue;
        }

        match section {
            Some("members") => {
                if !raw.starts_with("        - ") {
                    return Err(format!(
                        "nestpkg.workspace:{}: expected member entry `        - path`",
                        line + 1
                    ));
                }
                let value = content.strip_prefix("- ").ok_or_else(|| {
                    format!("nestpkg.workspace:{}: invalid member entry", line + 1)
                })?;
                let path = PathBuf::from(value);
                if path.as_os_str().is_empty()
                    || path
                        .components()
                        .any(|component| !matches!(component, Component::Normal(_)))
                {
                    return Err(format!(
                        "nestpkg.workspace:{}: member path must be relative and cannot contain `.` or `..`",
                        line + 1
                    ));
                }
                members.push(path);
            }
            Some("dependencies") => {
                let stripped = raw.strip_prefix("    ").ok_or_else(|| {
                    format!(
                        "nestpkg.workspace:{}: dependency declarations must be indented",
                        line + 1
                    )
                })?;
                dependency_lines.push(stripped.to_string());
            }
            _ => {
                return Err(format!(
                    "nestpkg.workspace:{}: expected `    members:` or `    dependencies:`",
                    line + 1
                ))
            }
        }
    }
    if !sections.contains("members") {
        return Err("nestpkg.workspace: missing `members:`".to_string());
    }

    let dependencies = if dependency_lines.is_empty() {
        HashMap::new()
    } else {
        let mut synthetic = String::from(
            "package:\n    name: workspace_config\n    version: 0.0.0\ndependencies:\n",
        );
        for line in dependency_lines {
            synthetic.push_str(&line);
            synthetic.push('\n');
        }
        crate::manifest::parse_manifest(&synthetic)
            .map_err(|error| format!("nestpkg.workspace dependencies: {error}"))?
            .dependencies
            .into_iter()
            .map(|dependency| (dependency.name.clone(), dependency))
            .collect()
    };
    Ok((members, dependencies))
}

fn expand_member_manifest(
    text: &str,
    workspace_dependencies: &HashMap<String, crate::manifest::Dependency>,
    workspace_root: &Path,
    member_root: &Path,
) -> Result<String, String> {
    Ok(expand_member_manifest_with_entries(
        text,
        workspace_dependencies,
        workspace_root,
        member_root,
    )?
    .0)
}

fn expand_member_manifest_with_entries(
    text: &str,
    workspace_dependencies: &HashMap<String, crate::manifest::Dependency>,
    workspace_root: &Path,
    member_root: &Path,
) -> Result<(String, Vec<(String, String)>), String> {
    let lines: Vec<&str> = text.lines().collect();
    let mut output = String::new();
    let mut inherited_entries = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        output.push_str(line);
        output.push('\n');
        let section = line.trim();
        if (section == "dependencies:" || section == "dev_dependencies:")
            && line.trim_start() == line
        {
            index += 1;
            while index < lines.len() {
                let entry = lines[index];
                if entry.trim().is_empty() || entry.trim_start().starts_with('#') {
                    output.push_str(entry);
                    output.push('\n');
                    index += 1;
                    continue;
                }
                if !entry.starts_with("    ") {
                    break;
                }
                if entry.starts_with("        ") {
                    output.push_str(entry);
                    output.push('\n');
                    index += 1;
                    continue;
                }
                let mut end = index + 1;
                while end < lines.len()
                    && (lines[end].trim().is_empty()
                        || lines[end].starts_with("        ")
                        || lines[end].trim_start().starts_with('#'))
                {
                    end += 1;
                }
                let entry_name = entry
                    .trim()
                    .split_once(':')
                    .map(|(name, _)| name)
                    .unwrap_or("");
                let body = &lines[index + 1..end];
                let inheritance = body.iter().find_map(|body_line| {
                    let value = body_line.split('#').next().unwrap_or("").trim();
                    value.strip_prefix("workspace:").map(str::trim)
                });
                if let Some(value) = inheritance {
                    if value != "true"
                        || entry.trim().split_once(':').map(|(_, v)| v.trim()) != Some("")
                    {
                        return Err(format!(
                            "dependency `{entry_name}` must use `workspace: true` in its own block"
                        ));
                    }
                    if body.iter().any(|body_line| {
                        let value = body_line.split('#').next().unwrap_or("").trim();
                        !value.is_empty() && value != "workspace: true"
                    }) {
                        return Err(format!(
                            "dependency `{entry_name}` cannot combine `workspace: true` with local fields"
                        ));
                    }
                    let dependency = workspace_dependencies.get(entry_name).ok_or_else(|| {
                        format!(
                            "dependency `{entry_name}` inherits from workspace dependencies but is not declared there"
                        )
                    })?;
                    let expanded =
                        render_inherited_dependency(dependency, workspace_root, member_root)?;
                    let original = format!("{}\n", lines[index..end].join("\n"));
                    output.push_str(&expanded);
                    inherited_entries.push((expanded, original));
                } else {
                    output.push_str(entry);
                    output.push('\n');
                    for body_line in body {
                        output.push_str(body_line);
                        output.push('\n');
                    }
                }
                index = end;
            }
            continue;
        }
        index += 1;
    }
    Ok((output, inherited_entries))
}

fn render_inherited_dependency(
    dependency: &crate::manifest::Dependency,
    workspace_root: &Path,
    member_root: &Path,
) -> Result<String, String> {
    use crate::manifest::{Source, VersionReq};

    let mut output = format!("    {}:\n", dependency.name);
    let version = match dependency.req {
        VersionReq::Caret(version) => version.to_string(),
        VersionReq::Exact(version) => format!("={version}"),
    };
    output.push_str(&format!("        version: {version}\n"));
    if dependency.tier != crate::manifest::Tier::Native {
        output.push_str(&format!("        tier: {}\n", dependency.tier.as_str()));
    }
    if dependency.opt_in {
        output.push_str("        opt_in: true\n");
    }
    match &dependency.source {
        Source::Registry => {}
        Source::Path(path) => {
            let target = workspace_root.join(path).canonicalize().map_err(|error| {
                format!(
                    "workspace dependency `{}` path `{path}` is unavailable: {error}",
                    dependency.name
                )
            })?;
            let relative = relative_path(member_root, &target)?;
            output.push_str(&format!(
                "        path: {}\n",
                quote_path(&relative.to_string_lossy().replace('\\', "/"))
            ));
        }
        Source::Git { url, rev } => {
            output.push_str(&format!("        git: {}\n", quote_path(url)));
            if let Some(rev) = rev {
                output.push_str(&format!("        rev: {}\n", quote_path(rev)));
            }
        }
    }
    Ok(output)
}

fn quote_path(path: &str) -> String {
    if path.chars().any(char::is_whitespace) || path.contains('#') || path.contains('"') {
        format!("\"{}\"", path.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        path.to_string()
    }
}

pub(crate) fn parse_member_manifest(
    project: &Path,
    text: &str,
) -> Result<crate::manifest::Manifest, String> {
    let direct = crate::manifest::parse_manifest(text).map_err(|error| error.to_string());
    if direct.is_ok() {
        return direct;
    }
    let project = canonical(project);
    let Some(workspace) = discover(&project)? else {
        return direct;
    };
    if project == workspace.root {
        return Err("workspace root has no package manifest".to_string());
    }
    let member = workspace
        .members
        .iter()
        .find(|member| member.path == project)
        .ok_or_else(|| {
            format!(
                "{} is inside a workspace but is not a member package root",
                project.display()
            )
        })?;
    let expanded =
        expand_member_manifest(text, &workspace.dependencies, &workspace.root, &member.path)?;
    crate::manifest::parse_manifest(&expanded).map_err(|error| error.to_string())
}

pub(crate) fn upsert_member_dependency_text(
    project: &Path,
    text: &str,
    section: &str,
    dependency: &crate::manifest::Dependency,
) -> Result<String, String> {
    let project = canonical(project);
    let Some(workspace) = discover(&project)? else {
        return crate::manifest::upsert_dependency_text(text, section, dependency)
            .map_err(|error| error.to_string());
    };
    let member = workspace
        .members
        .iter()
        .find(|member| member.path == project)
        .ok_or_else(|| {
            format!(
                "{} is inside a workspace but is not a member package root",
                project.display()
            )
        })?;
    let (expanded, inherited) = expand_member_manifest_with_entries(
        text,
        &workspace.dependencies,
        &workspace.root,
        &member.path,
    )?;
    let mut updated = crate::manifest::upsert_dependency_text(&expanded, section, dependency)
        .map_err(|error| error.to_string())?;
    for (expanded_entry, original_entry) in inherited {
        updated = updated.replacen(&expanded_entry, &original_entry, 1);
    }
    Ok(updated)
}

/// Returns the workspace's merged direct-dependency manifest and shared lock
/// path when `project` is a workspace member. A replacement lets `noct add`
/// resolve the updated manifest before it is written to disk.
pub(crate) fn package_context(
    project: &Path,
    replacement: Option<(&Path, &crate::manifest::Manifest)>,
) -> Result<Option<(crate::manifest::Manifest, PathBuf)>, String> {
    let project = canonical(project);
    let Some(workspace) = discover(&project)? else {
        return Ok(None);
    };
    if project == workspace.root {
        return Err("workspace root is virtual; select a member with `--package <name>`".into());
    }

    let mut members = workspace.members.iter();
    let Some(first) = members.next() else {
        return Err("workspace has no members".into());
    };
    let mut aggregate = first.manifest.clone();
    aggregate.dependencies.clear();
    aggregate.dev_dependencies.clear();
    let mut sources: HashMap<String, (crate::manifest::Source, crate::manifest::Tier, PathBuf)> =
        HashMap::new();
    for member in std::iter::once(first).chain(members) {
        let manifest = replacement
            .filter(|(path, _)| canonical(path) == member.path.join(PACKAGE_FILE))
            .map(|(_, manifest)| manifest)
            .unwrap_or(&member.manifest);
        for dependency in manifest
            .dependencies
            .iter()
            .chain(&manifest.dev_dependencies)
        {
            let source_path = match &dependency.source {
                crate::manifest::Source::Path(path) => member.path.join(path),
                _ => PathBuf::new(),
            };
            if let Some((source, tier, existing_path)) = sources.get(&dependency.name) {
                let same_source = match (&dependency.source, source) {
                    (crate::manifest::Source::Registry, crate::manifest::Source::Registry) => true,
                    (crate::manifest::Source::Path(_), crate::manifest::Source::Path(_)) => {
                        canonical(&source_path).as_path() == existing_path.as_path()
                    }
                    (
                        crate::manifest::Source::Git { url: left, .. },
                        crate::manifest::Source::Git { url: right, .. },
                    ) => left == right,
                    _ => false,
                };
                if !same_source {
                    return Err(format!(
                        "workspace members declare `{}` from incompatible sources; the shared lock supports one source per package name",
                        dependency.name
                    ));
                }
                if *tier != dependency.tier {
                    return Err(format!(
                        "workspace members declare `{}` with conflicting trust tiers",
                        dependency.name
                    ));
                }
            } else {
                sources.insert(
                    dependency.name.clone(),
                    (
                        dependency.source.clone(),
                        dependency.tier,
                        canonical(&source_path),
                    ),
                );
            }
        }
        aggregate.dependencies.extend(aggregate_dependencies(
            manifest,
            member,
            &workspace.root,
            false,
        )?);
        aggregate.dev_dependencies.extend(aggregate_dependencies(
            manifest,
            member,
            &workspace.root,
            true,
        )?);
    }
    if !workspace
        .members
        .iter()
        .any(|member| project == member.path)
    {
        return Err(format!(
            "{} is inside a workspace but is not a member package root",
            project.display()
        ));
    }
    Ok(Some((aggregate, workspace.root.join("nestpkg.lock"))))
}

fn aggregate_dependencies(
    manifest: &crate::manifest::Manifest,
    member: &Member,
    workspace_root: &Path,
    dev: bool,
) -> Result<Vec<crate::manifest::Dependency>, String> {
    let dependencies = if dev {
        &manifest.dev_dependencies
    } else {
        &manifest.dependencies
    };
    dependencies
        .iter()
        .map(|dependency| {
            let mut dependency = dependency.clone();
            if let crate::manifest::Source::Path(path) = &dependency.source {
                let target = member.path.join(path);
                let relative = relative_path(workspace_root, &target)?;
                dependency.source =
                    crate::manifest::Source::Path(relative.to_string_lossy().replace('\\', "/"));
            }
            Ok(dependency)
        })
        .collect()
}

pub(crate) fn lock_source_path(project: &Path, source: &str) -> Result<String, String> {
    let project = canonical(project);
    let Some(workspace) = discover(&project)? else {
        return Ok(source.to_string());
    };
    let member = workspace
        .members
        .iter()
        .find(|member| member.path == project)
        .ok_or_else(|| {
            format!(
                "{} is inside a workspace but is not a member package root",
                project.display()
            )
        })?;
    let target = canonical(&member.path.join(source));
    let relative = relative_path(&workspace.root, &target)?;
    Ok(relative.to_string_lossy().replace('\\', "/"))
}

pub(crate) fn workspace_manifest(
    project: &Path,
) -> Result<Option<crate::manifest::Manifest>, String> {
    let project = canonical(project);
    let Some(workspace) = discover(&project)? else {
        return Ok(None);
    };
    let member = workspace
        .members
        .first()
        .ok_or_else(|| "workspace has no members".to_string())?;
    package_context(&member.path, None).map(|context| context.map(|(manifest, _)| manifest))
}

pub(crate) fn workspace_path_lock_entries(
    project: &Path,
    manifest: &crate::manifest::Manifest,
) -> Result<Option<Vec<crate::manifest::LockedPackage>>, String> {
    let project = canonical(project);
    let Some(workspace) = discover(&project)? else {
        return Ok(None);
    };
    let mut entries = HashMap::new();
    for dependency in manifest
        .dependencies
        .iter()
        .chain(&manifest.dev_dependencies)
    {
        let crate::manifest::Source::Path(path) = &dependency.source else {
            continue;
        };
        let target = workspace.root.join(path);
        let manifest_path = target.join(PACKAGE_FILE);
        let text = std::fs::read_to_string(&manifest_path).map_err(|error| {
            format!(
                "path dependency `{}` has no readable {PACKAGE_FILE} at {}: {error}",
                dependency.name,
                manifest_path.display()
            )
        })?;
        let package = parse_member_manifest(&target, &text)?;
        if package.package.name != dependency.name {
            return Err(format!(
                "path dependency `{}` resolves to package `{}` at {}",
                dependency.name,
                package.package.name,
                target.display()
            ));
        }
        if !crate::manifest::req_satisfied(dependency.req, package.package.version) {
            return Err(format!(
                "path dependency `{}` version {} does not satisfy its workspace requirement",
                dependency.name, package.package.version
            ));
        }
        entries.insert(
            dependency.name.clone(),
            crate::manifest::LockedPackage {
                name: dependency.name.clone(),
                version: package.package.version,
                source: crate::manifest::Source::Path(path.clone()),
                content: None,
                tier: dependency.tier,
                signed_by: None,
                experimental: false,
            },
        );
    }
    let mut entries: Vec<_> = entries.into_values().collect();
    entries.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(Some(entries))
}

pub(crate) fn shared_lock_path(project: &Path) -> Result<Option<PathBuf>, String> {
    Ok(discover(&canonical(project))?.map(|workspace| workspace.root.join("nestpkg.lock")))
}

pub(crate) fn resolve_path_dependency(
    project: &Path,
    name: &str,
    source: &str,
) -> Result<PathBuf, String> {
    let project = canonical(project);
    let Some(workspace) = discover(&project)? else {
        return Ok(project.join(source));
    };
    let target = canonical(&workspace.root.join(source));
    for member in &workspace.members {
        if member
            .manifest
            .dependencies
            .iter()
            .chain(&member.manifest.dev_dependencies)
            .any(|dependency| {
                dependency.name.as_str() == name
                    && match &dependency.source {
                        crate::manifest::Source::Path(path) => {
                            canonical(&member.path.join(path)) == target
                        }
                        _ => false,
                    }
            })
        {
            return Ok(target);
        }
    }
    Err(format!(
        "shared lock path dependency `{name}` ({source}) is not declared by any workspace member"
    ))
}

fn relative_path(base: &Path, target: &Path) -> Result<PathBuf, String> {
    let base = canonical(base);
    let target = canonical(target);
    let base_components: Vec<_> = base.components().collect();
    let target_components: Vec<_> = target.components().collect();
    let common = base_components
        .iter()
        .zip(&target_components)
        .take_while(|(left, right)| left == right)
        .count();
    let same_root = match (base_components.first(), target_components.first()) {
        (Some(Component::Prefix(left)), Some(Component::Prefix(right))) => {
            left == right && base_components.get(1) == target_components.get(1)
        }
        (Some(Component::RootDir), Some(Component::RootDir)) => true,
        _ => false,
    };
    if common == 0 || !same_root {
        return Err(format!(
            "cannot express path `{}` relative to `{}`",
            target.display(),
            base.display()
        ));
    }
    let mut relative = PathBuf::new();
    for component in &base_components[common..] {
        if matches!(component, Component::Normal(_)) {
            relative.push("..");
        }
    }
    for component in &target_components[common..] {
        relative.push(component.as_os_str());
    }
    if relative.as_os_str().is_empty() {
        relative.push(".");
    }
    Ok(relative)
}

fn canonical(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}
