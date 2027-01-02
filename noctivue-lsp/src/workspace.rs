//! Workspace-scoped state: folders, settings, watched files and the
//! workspace-symbol index lifecycle.
//!
//! Boundary: everything that depends on *where the project is* rather than on
//! one open document. The index build runs on a background thread and
//! publishes through a generation-guarded slot, so the message loop and the
//! request workers only ever `try_lock` it. Per-document re-analysis
//! triggered by watched-file events is delegated back to [`ServerState`].
//!
//! Settings arrive from `initializationOptions` during `initialize` and are
//! replaced later by `workspace/configuration` responses (or an inline
//! `workspace/didChangeConfiguration` payload when the client cannot pull
//! configuration). What a change affects, and when:
//! - `workspaceDiagnostics` gates `workspace/diagnostic` at request time, so
//!   it takes effect immediately.
//! - `workspaceFeatures`, `workspaceMaxFiles` and `workspaceExclude` are read
//!   when an index build starts; they apply to the *next* rebuild (a folder
//!   change, or a server restart), not to the index already in memory.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use lsp_server::{Message, Notification};
use lsp_types::*;

use crate::convert::{fs_path_to_uri, uri_to_fs_path};
use crate::server::{log_message, ServerState};
use crate::store::store_root;
use crate::worker::lock;

/// Shared workspace-index slot with a monotonic generation guard.
///
/// Background builds increment `generation` before starting and may only
/// publish when the slot still carries their generation. A workspace-folder
/// change therefore supersedes an in-flight build instead of racing it.
struct IndexSlot {
    generation: u64,
    index: Option<noct_index::Index>,
}

/// What a cross-file reference / rename search needs from the index, copied
/// out so the workspace lock is released before any file is read.
pub(crate) struct ReferenceScope {
    /// Symbols declaring the name (deterministic order, same file first).
    pub(crate) definitions: Vec<noct_index::Symbol>,
    /// Defining files plus every file that transitively imports one.
    pub(crate) files: Vec<PathBuf>,
}

/// Subset of the client's settings object this server reads.
///
/// The VS Code extension sends `workspaceFeatures`, `workspaceDiagnostics`,
/// `workspaceMaxFiles` and `workspaceExclude` (the `noctivue` configuration
/// section). Absent keys keep the historical defaults: workspace features
/// on, a 500-file cap and no user excludes. The same parser handles
/// `initializationOptions` and later `workspace/configuration` responses, so
/// both sources cannot drift apart.
#[derive(Debug, Clone)]
pub(crate) struct WorkspaceInitOptions {
    /// Gate for workspace indexing (and workspace diagnostics).
    pub(crate) workspace_features: bool,
    /// Gate for `workspace/diagnostic` (read per request: immediate).
    pub(crate) workspace_diagnostics: bool,
    /// Cap on files per index build; `None` means the 500 default.
    pub(crate) workspace_max_files: Option<usize>,
    /// Extra directory-name excludes on top of the index defaults.
    pub(crate) workspace_exclude: Vec<String>,
}

impl Default for WorkspaceInitOptions {
    fn default() -> Self {
        Self {
            workspace_features: true,
            workspace_diagnostics: true,
            workspace_max_files: None,
            workspace_exclude: Vec::new(),
        }
    }
}

impl WorkspaceInitOptions {
    /// Read the option object; a missing or malformed value yields defaults
    /// (never an error - the server must start regardless).
    fn parse(value: Option<&serde_json::Value>) -> Self {
        let mut options = Self::default();
        let Some(object) = value.and_then(|value| value.as_object()) else {
            return options;
        };
        if let Some(enabled) = object.get("workspaceFeatures").and_then(|v| v.as_bool()) {
            options.workspace_features = enabled;
        }
        if let Some(enabled) = object.get("workspaceDiagnostics").and_then(|v| v.as_bool()) {
            options.workspace_diagnostics = enabled;
        }
        if let Some(max) = object.get("workspaceMaxFiles").and_then(|v| v.as_u64()) {
            options.workspace_max_files = Some(max as usize);
        }
        if let Some(excludes) = object.get("workspaceExclude").and_then(|v| v.as_array()) {
            options.workspace_exclude = excludes
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect();
        }
        options
    }

    /// One-line rendering for the `window/logMessage` acknowledgement.
    fn summary(&self) -> String {
        let max_files = self
            .workspace_max_files
            .map_or_else(|| "default(500)".to_string(), |max| max.to_string());
        format!(
            "workspaceFeatures={}, workspaceDiagnostics={}, workspaceMaxFiles={}, workspaceExclude={:?}",
            self.workspace_features, self.workspace_diagnostics, max_files, self.workspace_exclude
        )
    }
}

/// Workspace folders + settings + the shared symbol index.
pub(crate) struct Workspace {
    /// Workspace folders from `initialize` / `workspaceFolders` changes, as
    /// (client URI, filesystem path).
    folders: Vec<(Uri, PathBuf)>,
    /// Client-provided initialization options (extension settings).
    init_options: WorkspaceInitOptions,
    /// Workspace symbol index, built in the background on `initialized`.
    /// `None` until a build finishes; requests never wait on the build.
    index: Arc<Mutex<IndexSlot>>,
    /// Whether the background build was already started (one per server).
    index_build_started: bool,
}

impl Workspace {
    pub(crate) fn new() -> Self {
        Self {
            folders: Vec::new(),
            init_options: WorkspaceInitOptions::default(),
            index: Arc::new(Mutex::new(IndexSlot {
                generation: 0,
                index: None,
            })),
            index_build_started: false,
        }
    }

    /// Keep what later features need from `initialize`. Older clients send
    /// only the single root URI; treat it as one folder.
    pub(crate) fn configure(
        &mut self,
        workspace_folders: Option<Vec<WorkspaceFolder>>,
        root_uri: Option<Uri>,
        initialization_options: Option<serde_json::Value>,
    ) {
        self.init_options = WorkspaceInitOptions::parse(initialization_options.as_ref());
        self.folders = workspace_folders
            .unwrap_or_default()
            .into_iter()
            .filter_map(|folder| {
                let path = uri_to_fs_path(folder.uri.as_str())?;
                Some((folder.uri, path))
            })
            .collect();
        if self.folders.is_empty() {
            if let Some(root_uri) = root_uri {
                if let Some(path) = uri_to_fs_path(root_uri.as_str()) {
                    self.folders.push((root_uri, path));
                }
            }
        }
    }

    /// Replace the settings from a `workspace/configuration` response (or
    /// an inline `workspace/didChangeConfiguration` payload).
    ///
    /// Replace, not merge: the client answers with the whole `noctivue`
    /// section, so a key it dropped is a key the user reset to its default.
    /// See the module docs for which settings act immediately and which wait
    /// for the next index rebuild.
    pub(crate) fn apply_settings(&mut self, value: &serde_json::Value) {
        self.init_options = WorkspaceInitOptions::parse(Some(value));
    }

    /// The settings currently in force (tests and request-time gates).
    pub(crate) fn settings(&self) -> &WorkspaceInitOptions {
        &self.init_options
    }

    /// One-line settings summary for the log acknowledgement.
    pub(crate) fn settings_summary(&self) -> String {
        self.init_options.summary()
    }

    /// Whether `workspace/diagnostic` should report anything. Read per
    /// request, so a settings change applies immediately.
    pub(crate) fn workspace_diagnostics_enabled(&self) -> bool {
        self.settings().workspace_diagnostics
    }

    /// Cap on files per index build and per workspace diagnostic sweep
    /// (default 500, `workspaceMaxFiles`).
    pub(crate) fn workspace_max_files(&self) -> usize {
        self.settings().workspace_max_files.unwrap_or(500)
    }

    /// Spawn the background workspace index build (once per server).
    ///
    /// The message loop is never blocked: the thread owns the scan and the
    /// index appears in the shared slot when it finishes. With no workspace
    /// folders (or workspace features disabled) nothing is built and open
    /// documents keep working as before.
    pub(crate) fn start_index_build(&mut self, sender: &crossbeam_channel::Sender<Message>) {
        if self.index_build_started
            || self.folders.is_empty()
            || !self.init_options.workspace_features
        {
            return;
        }
        self.index_build_started = true;
        self.spawn_index_build(sender);
    }

    /// Rebuild the workspace index on a background thread.
    ///
    /// Used by `initialized` (cold start) and by workspace-folder changes.
    /// On start-up the per-workspace cache is loaded and reconciled instead
    /// of a cold build when it exists; the result is written back afterwards.
    /// Only the newest generation may publish, so a stale build cannot
    /// overwrite a newer one.
    pub(crate) fn spawn_index_build(&mut self, sender: &crossbeam_channel::Sender<Message>) {
        if !self.init_options.workspace_features {
            return;
        }
        let roots: Vec<PathBuf> = self.folders.iter().map(|(_, path)| path.clone()).collect();
        let mut package_roots = vec![store_root()];
        for root in &roots {
            if let Some(manifest_dir) = nearest_manifest_dir(root) {
                for path_root in path_dependency_roots(&manifest_dir) {
                    if !package_roots.contains(&path_root) {
                        package_roots.push(path_root);
                    }
                }
            }
        }

        let mut excludes = noct_index::IndexOptions::default().excludes;
        for pattern in &self.init_options.workspace_exclude {
            if !pattern.is_empty() && !excludes.contains(pattern) {
                excludes.push(pattern.clone());
            }
        }
        let max_files = self.workspace_max_files();
        // One cache location: the first folder. The index covers every
        // folder, but a cache path must be chosen, and the first is stable.
        let cache_path = roots
            .first()
            .map(|root| root.join(".noct").join("index-v1.json"));

        let generation = {
            let Ok(mut slot) = self.index.lock() else {
                return;
            };
            slot.generation += 1;
            slot.generation
        };

        let shared = Arc::clone(&self.index);
        let sender = sender.clone();
        std::thread::spawn(move || {
            let options = noct_index::IndexOptions {
                roots,
                package_roots,
                excludes,
                max_files,
            };
            // Incremental start-up path: load the last snapshot and reconcile
            // it against the folders. Anything unreadable is a cache miss.
            let cached = cache_path
                .as_deref()
                .and_then(|path| noct_index::Index::load_from(path).ok().flatten());
            let mut from_cache = cached.is_some();
            let result = match cached {
                Some(mut index) => match index.reconcile(&options) {
                    Ok(report) => Ok((index, report)),
                    Err(error) => {
                        log_message(
                            &sender,
                            2,
                            format!("workspace index cache unusable ({error}); rebuilding"),
                        );
                        from_cache = false;
                        noct_index::Index::build(&options)
                    }
                },
                None => noct_index::Index::build(&options),
            };
            match result {
                Ok((index, report)) => {
                    let Ok(mut slot) = shared.lock() else {
                        return;
                    };
                    if slot.generation != generation {
                        return; // superseded by a newer workspace-folder change
                    }
                    slot.index = Some(index);
                    // Persist for the next start-up. Done under the slot lock
                    // from a background thread: the message loop only
                    // try_locks, so it is never blocked by the write.
                    if let Some(path) = &cache_path {
                        if let Some(index) = slot.index.as_ref() {
                            if let Err(error) = index.save_to(path) {
                                log_message(
                                    &sender,
                                    2,
                                    format!("workspace index cache not saved: {error}"),
                                );
                            }
                        }
                    }
                    let suffix = if report.truncated {
                        format!(" (truncated at {max_files}; raise workspaceMaxFiles)")
                    } else {
                        String::new()
                    };
                    let cache_note = if from_cache { " (from cache)" } else { "" };
                    log_message(
                        &sender,
                        3,
                        format!(
                            "workspace index ready: {} file(s) indexed, {} skipped{}{}",
                            report.files_indexed, report.files_skipped, suffix, cache_note
                        ),
                    );
                }
                Err(error) => {
                    eprintln!("noctivue-analyzer: workspace index build failed: {error}");
                }
            }
        });
    }

    /// Keep the workspace folder list current and rebuild the index in the
    /// background: added folders bring new files, removed ones must stop
    /// being indexed. The generation guard makes an in-flight older build a
    /// no-op when it finishes late.
    pub(crate) fn change_folders(
        &mut self,
        event: WorkspaceFoldersChangeEvent,
        sender: &crossbeam_channel::Sender<Message>,
    ) {
        let before: Vec<Uri> = self.folders.iter().map(|(uri, _)| uri.clone()).collect();
        for removed in event.removed {
            self.folders.retain(|(uri, _)| *uri != removed.uri);
        }
        for added in event.added {
            if self.folders.iter().any(|(uri, _)| *uri == added.uri) {
                continue;
            }
            if let Some(path) = uri_to_fs_path(added.uri.as_str()) {
                self.folders.push((added.uri, path));
            }
        }
        let after: Vec<Uri> = self.folders.iter().map(|(uri, _)| uri.clone()).collect();
        if before != after {
            self.spawn_index_build(sender);
        }
    }

    /// Reconcile the index with watched-file events and return the affected
    /// (reverse) dependencies. Changed/created `.nv` files under an indexed
    /// workspace folder are re-read; deleted ones are removed. The caller
    /// re-analyzes any affected document that is open, so a cached analysis
    /// cannot outlive an edit made outside the editor.
    pub(crate) fn apply_watched_changes(&mut self, changes: Vec<FileEvent>) -> Vec<PathBuf> {
        // Filter before locking: root checks touch the filesystem.
        let mut nv_changes: Vec<(FileChangeType, PathBuf)> = Vec::new();
        for event in changes {
            let Some(path) = uri_to_fs_path(event.uri.as_str()) else {
                continue;
            };
            if path.extension().and_then(|extension| extension.to_str()) != Some("nv") {
                continue;
            }
            if !self.is_under_indexed_root(&path) {
                continue;
            }
            nv_changes.push((event.typ, path));
        }

        // Brief lock only; analysis happens after it is released.
        let mut affected: Vec<PathBuf> = Vec::new();
        {
            let Ok(mut guard) = self.index.try_lock() else {
                return Vec::new(); // a build is finishing; the next notification catches up
            };
            let Some(index) = guard.index.as_mut() else {
                return Vec::new();
            };
            for (change, path) in nv_changes {
                match change {
                    FileChangeType::CREATED | FileChangeType::CHANGED => {
                        affected.extend(index.update_file(&path));
                    }
                    FileChangeType::DELETED => {
                        // Direct importers are returned so open ones can be
                        // re-analyzed against the shrunken index.
                        affected.extend(index.remove_file(&path));
                    }
                    _ => {}
                }
            }
        }
        affected.sort();
        affected.dedup();
        affected
    }

    /// Whether `path` lies under one of the indexed workspace folders.
    /// Canonicalized so a client's URI spelling and the index's canonical
    /// entries compare equal on Windows. A path that no longer exists (a
    /// deleted file) is normalized through its parent directory instead.
    fn is_under_indexed_root(&self, path: &Path) -> bool {
        let canonical = normalize_path(path);
        self.folders.iter().any(|(_, root)| {
            let root = normalize_path(root);
            canonical.starts_with(root)
        })
    }

    /// Symbols for `query` from the index, or `None` while the background
    /// build is still running (callers then use their old fallback).
    ///
    /// The lock is released before the returned symbols are converted: no
    /// analysis or I/O ever happens under it.
    pub(crate) fn index_symbols(&self, query: &str) -> Option<Vec<noct_index::Symbol>> {
        let guard = self.index.try_lock().ok()?;
        let index = guard.index.as_ref()?;
        Some(index.symbols(query).into_iter().cloned().collect())
    }

    /// Candidate definitions for `name` visible from `from` through the
    /// index's import closure (`None` when the index is not ready).
    pub(crate) fn index_definitions(
        &self,
        name: &str,
        from: &Path,
    ) -> Option<Vec<noct_index::Symbol>> {
        let guard = self.index.try_lock().ok()?;
        let index = guard.index.as_ref()?;
        Some(index.definition(name, from).into_iter().cloned().collect())
    }

    /// Members reachable through `type_name`, or `None` while the index is
    /// not ready: the type's own members (struct fields, enum variants,
    /// extension methods, contract members) plus the members of every contract
    /// it implements (`extend Type with Contract`).
    pub(crate) fn index_members_for_type(
        &self,
        type_name: &str,
    ) -> Option<Vec<noct_index::Symbol>> {
        let guard = self.index.try_lock().ok()?;
        let index = guard.index.as_ref()?;
        let mut members: Vec<noct_index::Symbol> =
            index.members(type_name).into_iter().cloned().collect();
        for symbol in index.symbols("extend ") {
            let Some(rest) = symbol.name.strip_prefix("extend ") else {
                continue;
            };
            let (target, contract) = rest
                .split_once(" with ")
                .map_or((rest, None), |(target, contract)| {
                    (target, Some(contract.trim()))
                });
            if target.trim() != type_name {
                continue;
            }
            if let Some(contract) = contract {
                members.extend(index.members(contract).into_iter().cloned());
            }
        }
        members.sort_by(|a, b| {
            a.name
                .cmp(&b.name)
                .then(a.kind.cmp(&b.kind))
                .then(a.container.cmp(&b.container))
                .then(a.span.start.cmp(&b.span.start))
        });
        members.dedup_by(|a, b| {
            a.name == b.name && a.kind == b.kind && a.container == b.container && a.span == b.span
        });
        Some(members)
    }

    /// Every indexed file as `(path, package root)`, or `None` while the
    /// index is not ready. Import-path completion derives module paths from
    /// these (bounded: only files the index actually holds).
    pub(crate) fn index_file_paths(&self) -> Option<Vec<(PathBuf, Option<PathBuf>)>> {
        let guard = self.index.try_lock().ok()?;
        let index = guard.index.as_ref()?;
        Some(
            index
                .files()
                .into_iter()
                .map(|file| (file.path.clone(), file.package_root.clone()))
                .collect(),
        )
    }

    /// Files relevant to references/rename of `name` from `from`: the files
    /// that declare it plus every file that transitively imports one of
    /// them (`None` while the index is not ready). Empty `files` means the
    /// index knows no declaration - callers keep their same-document
    /// fallback.
    pub(crate) fn index_reference_scope(&self, name: &str, from: &Path) -> Option<ReferenceScope> {
        let guard = self.index.try_lock().ok()?;
        let index = guard.index.as_ref()?;
        let definitions: Vec<noct_index::Symbol> =
            index.definition(name, from).into_iter().cloned().collect();
        let mut files: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
        let mut frontier: Vec<PathBuf> = Vec::new();
        for definition in &definitions {
            if files.insert(definition.path.clone()) {
                frontier.push(definition.path.clone());
            }
        }
        while let Some(path) = frontier.pop() {
            for importer in index.importers(&path) {
                let importer = importer.to_path_buf();
                if files.insert(importer.clone()) {
                    frontier.push(importer);
                }
            }
        }
        Some(ReferenceScope {
            definitions,
            files: files.into_iter().collect(),
        })
    }
}

impl ServerState {
    /// Watched-file notifications from the client (the extension registers
    /// watchers for `*.nv`, `*.nvpm`, `nestpkg.lock` and `nestpkg.workspace`).
    pub(crate) fn handle_did_change_watched_files(&mut self, notif: Notification) {
        let params: DidChangeWatchedFilesParams = match serde_json::from_value(notif.params) {
            Ok(params) => params,
            Err(error) => {
                eprintln!("Failed to parse didChangeWatchedFiles params: {error}");
                return;
            }
        };
        // Workspace lock for the index reconciliation, then documents lock
        // for the affected open files: never both at once.
        let affected = lock(&self.shared.workspace).apply_watched_changes(params.changes);
        let open_affected: Vec<(Uri, i32, String, u64)> = {
            let mut documents = lock(&self.shared.documents);
            affected
                .iter()
                .filter_map(|path| {
                    let uri: Uri = fs_path_to_uri(path).parse().ok()?;
                    // The world changed under these documents: drop their
                    // cached analysis and supersede in-flight analyses.
                    let generation = documents.invalidate(&uri)?;
                    let document = documents.get(&uri)?;
                    Some((
                        uri,
                        document.version(),
                        document.text().to_string(),
                        generation,
                    ))
                })
                .collect()
        };
        for (uri, version, text, generation) in open_affected {
            self.spawn_push_analysis(uri, version, text, generation, false);
        }
    }

    pub(crate) fn handle_did_change_workspace_folders(&mut self, notif: Notification) {
        let params: DidChangeWorkspaceFoldersParams = match serde_json::from_value(notif.params) {
            Ok(params) => params,
            Err(error) => {
                eprintln!("Failed to parse didChangeWorkspaceFolders params: {error}");
                return;
            }
        };
        lock(&self.shared.workspace).change_folders(params.event, &self.connection.sender);
    }
}

/// Canonical path, falling back to canonicalizing the parent and keeping the
/// file name: a deleted file cannot canonicalize itself but must still
/// compare equal to entries stored while it existed.
pub(crate) fn normalize_path(path: &Path) -> PathBuf {
    if let Ok(canonical) = path.canonicalize() {
        return canonical;
    }
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let Ok(parent) = parent.canonicalize() {
            return parent.join(name);
        }
    }
    path.to_path_buf()
}

/// The compiler analyzes filesystem paths; LSP talks in URIs.
pub(crate) fn analysis_path(uri: &Uri) -> String {
    uri_to_fs_path(uri.as_str())
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| uri.to_string())
}

/// Package roots for the module graph, derived from the file's own
/// project manifest: the directories holding each declared `path:`
/// dependency.
///
/// The editor was reporting a false `E0101 cannot resolve imported
/// module` plus a flood of false `E0201 unknown identifier` squiggles for
/// any project with a first-party dependency, because the graph was built
/// with no roots while `noct run` on the very same file succeeded. The
/// CLI had the identical bug; both are fixed by handing the graph the
/// roots the manifest declares.
///
/// Two limits, stated rather than hidden:
/// - The content store is NOT supplied here. Its layout lives in the
///   toolchain (`noct-cli/src/store.rs`), not the compiler or the shared
///   `nestpkg` crate; the workspace index is what covers store-only packages
///   cross-file.
/// - Path dependencies are read from the nearest `nestpkg.nvpm`, walking
///   up from the file, which is the same project the CLI resolves against.
pub(crate) fn package_roots_for(uri: &Uri) -> Vec<PathBuf> {
    let Some(disk) = uri_to_fs_path(uri.as_str()) else {
        return Vec::new();
    };
    let Some(parent) = disk.parent() else {
        return Vec::new();
    };
    let Some(manifest_dir) = nearest_manifest_dir(parent) else {
        return Vec::new();
    };
    path_dependency_roots(&manifest_dir)
}

/// Nearest ancestor directory (inclusive) containing `nestpkg.nvpm`.
pub(crate) fn nearest_manifest_dir(start: &Path) -> Option<PathBuf> {
    let mut dir = Some(start.to_path_buf());
    while let Some(d) = dir {
        if d.join("nestpkg.nvpm").is_file() {
            return Some(d);
        }
        dir = d.parent().map(Path::to_path_buf);
    }
    None
}

/// Directories holding each declared `path:` dependency of the manifest in
/// `manifest_dir`.
///
/// The resolver's roots hold packages, so the containing directory is handed
/// over: it finds `<root>/<pkg>/lib/…` by listing them. A malformed manifest
/// contributes nothing (reporting it is the manifest language's job).
pub(crate) fn path_dependency_roots(manifest_dir: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(manifest_dir.join("nestpkg.nvpm")) else {
        return Vec::new();
    };
    let Ok(manifest) = ::nestpkg::parse_manifest(&text) else {
        return Vec::new();
    };
    let mut roots: Vec<PathBuf> = Vec::new();
    for dep in manifest
        .dependencies
        .iter()
        .chain(&manifest.dev_dependencies)
    {
        let ::nestpkg::Source::Path(rel) = &dep.source else {
            continue;
        };
        let dir = manifest_dir.join(rel);
        if let Some(parent) = dir.parent() {
            let parent = parent.to_path_buf();
            if parent.is_dir() && !roots.contains(&parent) {
                roots.push(parent);
            }
        }
    }
    roots
}

#[cfg(test)]
mod workspace_index_tests {
    use super::*;

    #[test]
    fn initialization_options_default_when_absent_and_parse_when_present() {
        let defaults = WorkspaceInitOptions::parse(None);
        assert!(defaults.workspace_features);
        assert_eq!(defaults.workspace_max_files, None);
        assert!(defaults.workspace_exclude.is_empty());

        let value = serde_json::json!({
            "workspaceFeatures": false,
            "workspaceMaxFiles": 42,
            "workspaceExclude": ["dist", ".cache"]
        });
        let parsed = WorkspaceInitOptions::parse(Some(&value));
        assert!(!parsed.workspace_features);
        assert_eq!(parsed.workspace_max_files, Some(42));
        assert_eq!(
            parsed.workspace_exclude,
            vec!["dist".to_string(), ".cache".to_string()]
        );
    }

    #[test]
    fn applied_settings_replace_the_previous_section_and_gate_workspace_diagnostics() {
        let mut workspace = Workspace::new();
        assert!(workspace.workspace_diagnostics_enabled());

        workspace.apply_settings(&serde_json::json!({
            "workspaceFeatures": false,
            "workspaceDiagnostics": false,
            "workspaceMaxFiles": 7,
            "workspaceExclude": ["dist"]
        }));
        assert!(!workspace.settings().workspace_features);
        assert!(!workspace.workspace_diagnostics_enabled());
        assert_eq!(workspace.settings().workspace_max_files, Some(7));
        assert!(workspace
            .settings_summary()
            .contains("workspaceDiagnostics=false"));

        // A later answer is the whole section: dropped keys reset to default.
        workspace.apply_settings(&serde_json::json!({ "workspaceDiagnostics": true }));
        assert!(workspace.workspace_diagnostics_enabled());
        assert_eq!(workspace.settings().workspace_max_files, None);
        assert!(workspace.settings().workspace_features);
    }
}
