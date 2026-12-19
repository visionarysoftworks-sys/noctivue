//! noctivue-analyzer — Noctivue Language Server Protocol (LSP) server.
//!
//! Engine name: `noctivue-analyzer` (the rust-analyzer / tsserver equivalent
//! for Noctivue: hover, go-to-definition, completions, references).
//! Binary name: `noctivue-lsp` (kept for VS Code extension + script compat).
//!
//! This server wraps the Noctivue compiler frontend and provides LSP features:
//! - Diagnostics (textDocument/publishDiagnostics)
//! - Hover (textDocument/hover)
//! - Go to Definition (textDocument/definition)
//! - Completion (textDocument/completion)
//! - DidOpen / DidChange / DidClose notifications

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use compiler::analysis::{
    analyze_file_with_roots, collect_impl_spans, definition_name_span, find_cross_file_target,
    find_definition_at, find_item_span, find_trait_context, find_type_at, get_completions,
    get_hover, hover_cross_file_at, name_span_in, nominal_name_of, parse_resolved, AnalysisResult,
};
use lsp_server::{Connection, Message, Notification, Request, Response};
use lsp_types::*;

mod convert;
mod nestpkg;
mod store;
mod text;

use convert::{
    completion_to_lsp, diagnostic_to_lsp, fs_path_to_uri, hover_to_lsp, identifier_at,
    line_position, span_to_range, uri_to_fs_path,
};
use store::store_root;
use text::LineIndex;

/// Bump on every behavior-changing server release so the `window/logMessage`
/// beacon in the client's Output panel identifies the running binary.
///
/// Engine: `noctivue-analyzer`. The beacon keeps the `noctivue-lsp` binary
/// name in parentheses so old Output-panel filters still match.
const SERVER_VERSION: &str = "0.0.15-m1-m6";

/// Open-document state (noctivue-analyzer).
///
/// `analysis` is the import-aware pipeline result computed once per
/// change in `analyze_and_publish` and shared by hover, definition,
/// type-definition, implementation, and completion. Handlers must read
/// this instead of re-running lex → parse → resolve → typecheck per
/// request (previously 3–4 full pipelines per keystroke).
struct OpenDocument {
    text: String,
    version: i32,
    /// `None` for nestpkg manifests/locks and `.nvir`/`.nvc` artifacts,
    /// which ride different pipelines (or none).
    analysis: Option<AnalysisResult>,
}

/// Shared workspace-index slot with a monotonic generation guard.
///
/// Background builds increment `generation` before starting and may only
/// publish when the slot still carries their generation. A workspace-folder
/// change therefore supersedes an in-flight build instead of racing it.
struct IndexSlot {
    generation: u64,
    index: Option<noct_index::Index>,
}

/// Subset of the client's `initializationOptions` this server reads.
///
/// The VS Code extension sends `workspaceFeatures`, `workspaceDiagnostics`,
/// `workspaceMaxFiles` and `workspaceExclude`. Absent keys keep the
/// historical defaults: workspace features on, a 500-file cap and no user
/// excludes.
#[derive(Debug, Clone)]
struct WorkspaceInitOptions {
    /// Gate for workspace indexing (and later, workspace diagnostics).
    workspace_features: bool,
    /// Kept for the diagnostics slices; this slice only indexes symbols.
    #[allow(dead_code)]
    workspace_diagnostics: bool,
    /// Cap on files per index build; `None` means the 500 default.
    workspace_max_files: Option<usize>,
    /// Extra directory-name excludes on top of the index defaults.
    workspace_exclude: Vec<String>,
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
}

struct ServerState {
    connection: Connection,
    documents: HashMap<Uri, OpenDocument>,
    capabilities: ServerCapabilities,
    /// Workspace folders from `initialize` / `workspaceFolders` changes, as
    /// (client URI, filesystem path).
    workspace_folders: Vec<(Uri, PathBuf)>,
    /// Client-provided initialization options (extension settings).
    init_options: WorkspaceInitOptions,
    /// Client capabilities from `initialize`, kept for feature gating in
    /// later slices; this slice only needs workspace folders.
    #[allow(dead_code)]
    client_capabilities: ClientCapabilities,
    /// Workspace symbol index, built in the background on `initialized`.
    /// `None` until a build finishes; requests never wait on the build.
    shared: Arc<Mutex<IndexSlot>>,
    /// Whether the background build was already started (one per server).
    index_build_started: bool,
}

impl ServerState {
    fn new(connection: Connection) -> Self {
        let capabilities = ServerCapabilities {
            text_document_sync: Some(TextDocumentSyncCapability::Kind(TextDocumentSyncKind::FULL)),
            hover_provider: Some(HoverProviderCapability::Simple(true)),
            definition_provider: Some(OneOf::Left(true)),
            // noctivue-analyzer: TS-parity navigation.
            type_definition_provider: Some(TypeDefinitionProviderCapability::Simple(true)),
            implementation_provider: Some(ImplementationProviderCapability::Simple(true)),
            completion_provider: Some(CompletionOptions {
                resolve_provider: Some(false),
                trigger_characters: Some(vec![".".to_string(), ":".to_string(), "(".to_string()]),
                ..Default::default()
            }),
            references_provider: Some(OneOf::Left(true)),
            rename_provider: Some(OneOf::Left(true)),
            document_symbol_provider: Some(OneOf::Left(true)),
            workspace_symbol_provider: Some(OneOf::Left(true)),
            document_formatting_provider: Some(OneOf::Left(true)),
            semantic_tokens_provider: Some(
                SemanticTokensServerCapabilities::SemanticTokensOptions(SemanticTokensOptions {
                    legend: SemanticTokensLegend {
                        token_types: vec![
                            "namespace".into(),
                            "type".into(),
                            "function".into(),
                            "variable".into(),
                            "keyword".into(),
                            "string".into(),
                            "number".into(),
                            "comment".into(),
                        ],
                        token_modifiers: vec![],
                    },
                    range: Some(true),
                    full: Some(SemanticTokensFullOptions::Bool(true)),
                    ..Default::default()
                }),
            ),
            signature_help_provider: Some(SignatureHelpOptions {
                trigger_characters: Some(vec!["(".into(), ",".into()]),
                retrigger_characters: Some(vec![",".into()]),
                work_done_progress_options: Default::default(),
            }),
            code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
            // Workspace folders are captured from `initialize` and kept in
            // sync through `workspace/didChangeWorkspaceFolders`.
            workspace: Some(WorkspaceServerCapabilities {
                workspace_folders: Some(WorkspaceFoldersServerCapabilities {
                    supported: Some(true),
                    change_notifications: Some(OneOf::Left(true)),
                }),
                file_operations: None,
            }),
            ..Default::default()
        };
        Self {
            connection,
            documents: HashMap::new(),
            capabilities,
            workspace_folders: Vec::new(),
            init_options: WorkspaceInitOptions::default(),
            client_capabilities: ClientCapabilities::default(),
            shared: Arc::new(Mutex::new(IndexSlot {
                generation: 0,
                index: None,
            })),
            index_build_started: false,
        }
    }

    fn run(&mut self) -> Result<()> {
        // Wait for initialize request
        let (init_params, init_id) = self.wait_for_initialize()?;
        self.capture_initialize_params(init_params);

        let init_response = InitializeResult {
            capabilities: self.capabilities.clone(),
            server_info: Some(ServerInfo {
                name: "noctivue-analyzer".to_string(),
                version: Some(SERVER_VERSION.to_string()),
            }),
            ..Default::default()
        };
        self.connection
            .sender
            .send(Message::Response(Response::new_ok(
                init_id,
                serde_json::to_value(init_response)?,
            )))?;

        // Wait for initialized notification
        loop {
            let msg = self.connection.receiver.recv()?;
            if let Message::Notification(notif) = msg {
                if notif.method == "initialized" {
                    break;
                }
            }
        }

        // Build the workspace index off the message loop (never blocks
        // requests; they use it only once it is ready).
        self.start_index_build();

        // Version beacon: proves in the client's Output panel exactly which
        // engine binary is answering requests. Engine name first, binary in
        // parens for back-compat with old Output-panel filters.
        let _ = self
            .connection
            .sender
            .send(Message::Notification(Notification::new(
                "window/logMessage".to_string(),
                serde_json::json!({
                    "type": 3,
                    "message": format!("noctivue-analyzer {SERVER_VERSION} ready (noctivue-lsp)"),
                }),
            )));

        // Main loop
        loop {
            let msg = self.connection.receiver.recv()?;
            match msg {
                Message::Request(req) => self.handle_request(req)?,
                Message::Notification(notif) => self.handle_notification(notif)?,
                Message::Response(_) => {}
            }
        }
        // unreachable
    }

    fn wait_for_initialize(&mut self) -> Result<(InitializeParams, lsp_server::RequestId)> {
        loop {
            let msg = self.connection.receiver.recv()?;
            match msg {
                Message::Request(req) if req.method == "initialize" => {
                    let params: InitializeParams = serde_json::from_value(req.params)?;
                    return Ok((params, req.id));
                }
                Message::Notification(notif) if notif.method == "exit" => {
                    std::process::exit(0);
                }
                _ => {}
            }
        }
    }

    /// Keep what later features need from `initialize`: workspace folders,
    /// extension settings and client capabilities. Clients without workspace
    /// folders (or options) behave exactly as before.
    #[allow(deprecated)] // `root_uri` is the pre-workspace-folders fallback.
    fn capture_initialize_params(&mut self, params: InitializeParams) {
        let InitializeParams {
            workspace_folders,
            root_uri,
            initialization_options,
            capabilities,
            ..
        } = params;

        self.init_options = WorkspaceInitOptions::parse(initialization_options.as_ref());
        self.client_capabilities = capabilities;

        self.workspace_folders = workspace_folders
            .unwrap_or_default()
            .into_iter()
            .filter_map(|folder| {
                let path = uri_to_fs_path(folder.uri.as_str())?;
                Some((folder.uri, path))
            })
            .collect();
        // Older clients send only the single root URI; treat it as one folder.
        if self.workspace_folders.is_empty() {
            if let Some(root_uri) = root_uri {
                if let Some(path) = uri_to_fs_path(root_uri.as_str()) {
                    self.workspace_folders.push((root_uri, path));
                }
            }
        }
    }

    /// Spawn the background workspace index build (once per server).
    ///
    /// The message loop is never blocked: the thread owns the scan and the
    /// index appears in `shared` when it finishes. With no workspace folders
    /// (or workspace features disabled) nothing is built and open documents
    /// keep working as before.
    fn start_index_build(&mut self) {
        if self.index_build_started
            || self.workspace_folders.is_empty()
            || !self.init_options.workspace_features
        {
            return;
        }
        self.index_build_started = true;
        self.spawn_index_build();
    }

    /// Rebuild the workspace index on a background thread.
    ///
    /// Used by `initialized` (cold start) and by workspace-folder changes.
    /// On start-up the per-workspace cache is loaded and reconciled instead
    /// of a cold build when it exists; the result is written back afterwards.
    /// Only the newest generation may publish, so a stale build cannot
    /// overwrite a newer one.
    fn spawn_index_build(&mut self) {
        if !self.init_options.workspace_features {
            return;
        }
        let roots: Vec<PathBuf> = self
            .workspace_folders
            .iter()
            .map(|(_, path)| path.clone())
            .collect();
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
        let max_files = self.init_options.workspace_max_files.unwrap_or(500);
        // One cache location: the first folder. The index covers every
        // folder, but a cache path must be chosen, and the first is stable.
        let cache_path = roots
            .first()
            .map(|root| root.join(".noct").join("index-v1.json"));

        let generation = {
            let Ok(mut slot) = self.shared.lock() else {
                return;
            };
            slot.generation += 1;
            slot.generation
        };

        let shared = Arc::clone(&self.shared);
        let sender = self.connection.sender.clone();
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

    fn handle_request(&mut self, req: Request) -> Result<()> {
        match req.method.as_str() {
            "textDocument/hover" => self.handle_hover(req),
            "textDocument/definition" => self.handle_definition(req),
            "textDocument/typeDefinition" => self.handle_type_definition(req),
            "textDocument/implementation" => self.handle_implementation(req),
            "textDocument/completion" => self.handle_completion(req),
            "textDocument/references" => self.handle_references(req),
            "textDocument/rename" => self.handle_rename(req),
            "textDocument/documentSymbol" => self.handle_document_symbols(req),
            "workspace/symbol" => self.handle_workspace_symbols(req),
            "textDocument/formatting" => self.handle_formatting(req),
            "textDocument/semanticTokens/full" => self.handle_semantic_tokens(req),
            "textDocument/semanticTokens/range" => self.handle_semantic_tokens_range(req),
            "shutdown" => self.handle_shutdown(req),
            "textDocument/signatureHelp" => self.handle_signature_help(req),
            "textDocument/codeAction" => self.handle_code_action(req),
            _ => {
                self.connection
                    .sender
                    .send(Message::Response(Response::new_err(
                        req.id,
                        lsp_server::ErrorCode::MethodNotFound as i32,
                        format!("Method not found: {}", req.method),
                    )))?;
            }
        }
        Ok(())
    }

    fn handle_notification(&mut self, notif: Notification) -> Result<()> {
        match notif.method.as_str() {
            "textDocument/didOpen" => self.handle_did_open(notif),
            "textDocument/didChange" => self.handle_did_change(notif),
            "textDocument/didClose" => self.handle_did_close(notif),
            "workspace/didChangeWatchedFiles" => self.handle_did_change_watched_files(notif),
            "workspace/didChangeWorkspaceFolders" => {
                self.handle_did_change_workspace_folders(notif)
            }
            "exit" => std::process::exit(0),
            _ => {}
        }
        Ok(())
    }

    fn handle_did_open(&mut self, notif: Notification) {
        let params: DidOpenTextDocumentParams = match serde_json::from_value(notif.params) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("Failed to parse didOpen params: {e}");
                return;
            }
        };
        let uri = params.text_document.uri;
        let text = params.text_document.text;
        let version = params.text_document.version;
        self.documents.insert(
            uri.clone(),
            OpenDocument {
                text: text.clone(),
                version,
                analysis: None,
            },
        );
        self.analyze_and_publish(&uri, version, &text);
    }

    fn handle_did_change(&mut self, notif: Notification) {
        let params: DidChangeTextDocumentParams = match serde_json::from_value(notif.params) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("Failed to parse didChange params: {e}");
                return;
            }
        };
        let uri = params.text_document.uri;
        let version = params.text_document.version;
        // FULL sync: the first change carries the whole document.
        if let Some(change) = params.content_changes.into_iter().next() {
            let text = change.text;
            self.documents.insert(
                uri.clone(),
                OpenDocument {
                    text: text.clone(),
                    version,
                    analysis: None,
                },
            );
            self.analyze_and_publish(&uri, version, &text);
        }
    }

    fn handle_did_close(&mut self, notif: Notification) {
        let params: DidCloseTextDocumentParams = match serde_json::from_value(notif.params) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("Failed to parse didClose params: {e}");
                return;
            }
        };
        self.documents.remove(&params.text_document.uri);
        self.publish_diagnostics(&params.text_document.uri, None, vec![]);
    }

    /// Watched-file notifications from the client (the extension registers
    /// watchers for `*.nv`, `*.nvpm`, `nestpkg.lock` and `nestpkg.workspace`).
    ///
    /// Changed/created `.nv` files under an indexed workspace folder are
    /// re-read into the index; deleted ones are removed. The returned
    /// (reverse) dependencies are then re-analyzed when they are open, so a
    /// cached analysis cannot outlive an edit made outside the editor.
    fn handle_did_change_watched_files(&mut self, notif: Notification) {
        let params: DidChangeWatchedFilesParams = match serde_json::from_value(notif.params) {
            Ok(params) => params,
            Err(error) => {
                eprintln!("Failed to parse didChangeWatchedFiles params: {error}");
                return;
            }
        };

        // Filter before locking: root checks touch the filesystem.
        let mut nv_changes: Vec<(FileChangeType, PathBuf)> = Vec::new();
        for event in params.changes {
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
            let Ok(mut guard) = self.shared.try_lock() else {
                return; // a build is finishing; the next notification catches up
            };
            let Some(index) = guard.index.as_mut() else {
                return;
            };
            for (change, path) in nv_changes {
                match change {
                    FileChangeType::CREATED | FileChangeType::CHANGED => {
                        affected.extend(index.update_file(&path));
                    }
                    FileChangeType::DELETED => {
                        // Direct importers are returned so open ones can be
                        // re-analyzed below against the shrunken index.
                        affected.extend(index.remove_file(&path));
                    }
                    _ => {}
                }
            }
        }

        affected.sort();
        affected.dedup();
        let open_affected: Vec<(Uri, i32, String)> = affected
            .iter()
            .filter_map(|path| {
                let uri: Uri = fs_path_to_uri(path).parse().ok()?;
                let doc = self.documents.get(&uri)?;
                Some((uri, doc.version, doc.text.clone()))
            })
            .collect();
        for (uri, version, text) in open_affected {
            if let Some(doc) = self.documents.get_mut(&uri) {
                doc.analysis = None;
            }
            self.analyze_and_publish(&uri, version, &text);
        }
    }

    /// Keep the workspace folder list current and rebuild the index in the
    /// background: added folders bring new files, removed ones must stop
    /// being indexed. The generation guard makes an in-flight older build a
    /// no-op when it finishes late.
    fn handle_did_change_workspace_folders(&mut self, notif: Notification) {
        let params: DidChangeWorkspaceFoldersParams = match serde_json::from_value(notif.params) {
            Ok(params) => params,
            Err(error) => {
                eprintln!("Failed to parse didChangeWorkspaceFolders params: {error}");
                return;
            }
        };
        let before: Vec<Uri> = self
            .workspace_folders
            .iter()
            .map(|(uri, _)| uri.clone())
            .collect();
        for removed in params.event.removed {
            self.workspace_folders
                .retain(|(uri, _)| *uri != removed.uri);
        }
        for added in params.event.added {
            if self
                .workspace_folders
                .iter()
                .any(|(uri, _)| *uri == added.uri)
            {
                continue;
            }
            if let Some(path) = uri_to_fs_path(added.uri.as_str()) {
                self.workspace_folders.push((added.uri, path));
            }
        }
        let after: Vec<Uri> = self
            .workspace_folders
            .iter()
            .map(|(uri, _)| uri.clone())
            .collect();
        if before != after {
            self.spawn_index_build();
        }
    }

    fn analyze_and_publish(&mut self, uri: &Uri, version: i32, text: &str) {
        if nestpkg::is_nestpkg_uri(uri) {
            self.publish_diagnostics(uri, Some(version), nestpkg::diagnostics_for_uri(uri, text));
            return;
        }
        if is_artifact_uri(uri) {
            // Build artifacts ride the `.nv` language (hover, completion,
            // symbols all work on dumps) but never get diagnostics:
            // they are generated, so error squiggles would be noise
            // (STYLE_GUIDE.md §6.7).
            self.publish_diagnostics(uri, Some(version), Vec::new());
            return;
        }
        let result = analyze_file_with_roots(analysis_path(uri), text, &package_roots_for(uri));
        let diagnostics: Vec<Diagnostic> = result
            .diagnostics
            .iter()
            .map(|d| diagnostic_to_lsp(&result.source, uri, d))
            .collect();
        if let Some(doc) = self.documents.get_mut(uri) {
            doc.analysis = Some(result);
        }
        self.publish_diagnostics(uri, Some(version), diagnostics);
    }

    /// Shared pipeline result for hover/definition/completion: the analysis
    /// cached at the last open/change, recomputed on demand only when the
    /// document was never analyzed (e.g. a request racing didOpen).
    fn cached_analysis(&mut self, uri: &Uri) -> Option<AnalysisResult> {
        if let Some(doc) = self.documents.get(uri) {
            if let Some(analysis) = &doc.analysis {
                return Some(analysis.clone());
            }
        }
        let text = self.documents.get(uri)?.text.clone();
        if nestpkg::is_nestpkg_uri(uri) || is_artifact_uri(uri) {
            return None;
        }
        let analysis = analyze_file_with_roots(analysis_path(uri), &text, &package_roots_for(uri));
        if let Some(doc) = self.documents.get_mut(uri) {
            doc.analysis = Some(analysis.clone());
        }
        Some(analysis)
    }

    /// Symbols for `query` from the index, or `None` while the background
    /// build is still running (callers then use their old fallback).
    ///
    /// The lock is released before the returned symbols are converted: no
    /// analysis or I/O ever happens under it.
    fn index_symbols(&self, query: &str) -> Option<Vec<noct_index::Symbol>> {
        let guard = self.shared.try_lock().ok()?;
        let index = guard.index.as_ref()?;
        Some(index.symbols(query).into_iter().cloned().collect())
    }

    /// Candidate definitions for `name` visible from `from` through the
    /// index's import closure (`None` when the index is not ready).
    fn index_definitions(&self, name: &str, from: &Path) -> Option<Vec<noct_index::Symbol>> {
        let guard = self.shared.try_lock().ok()?;
        let index = guard.index.as_ref()?;
        Some(index.definition(name, from).into_iter().cloned().collect())
    }

    /// LSP location for one index symbol. The range covers the declared name
    /// when it can be found in the file, else the whole declaration.
    fn location_for_symbol(&self, symbol: &noct_index::Symbol) -> Option<Location> {
        let (uri, text) = self.target_source(&symbol.path)?;
        let range = span_to_range(&text, &name_span_in(&text, &symbol.span, &symbol.name));
        Some(Location::new(uri, range))
    }

    #[allow(deprecated)] // `SymbolInformation::deprecated` has no replacement yet here.
    fn symbol_information(&self, symbol: &noct_index::Symbol) -> Option<SymbolInformation> {
        Some(SymbolInformation {
            name: symbol.name.clone(),
            kind: index_symbol_kind(symbol.kind),
            tags: None,
            deprecated: None,
            location: self.location_for_symbol(symbol)?,
            container_name: symbol.container.clone(),
        })
    }

    /// Definition fallback for the open document at `uri`: resolve the word
    /// under the cursor through the index's import closure. Empty when the
    /// index is absent or knows nothing.
    fn index_definition_locations(&self, uri: &Uri, position: Position) -> Vec<Location> {
        let Some(from) = uri_to_fs_path(uri.as_str()) else {
            return Vec::new();
        };
        let Some(text) = self.text_at(uri) else {
            return Vec::new();
        };
        let Some(name) = identifier_at(text, position) else {
            return Vec::new();
        };
        match self.index_definitions(&name, &from) {
            Some(symbols) => symbols
                .iter()
                .filter_map(|symbol| self.location_for_symbol(symbol))
                .collect(),
            None => Vec::new(),
        }
    }

    /// Whether `path` lies under one of the indexed workspace folders.
    /// Canonicalized so a client's URI spelling and the index's canonical
    /// entries compare equal on Windows. A path that no longer exists (a
    /// deleted file) is normalized through its parent directory instead.
    fn is_under_indexed_root(&self, path: &Path) -> bool {
        let canonical = normalize_path(path);
        self.workspace_folders.iter().any(|(_, root)| {
            let root = normalize_path(root);
            canonical.starts_with(root)
        })
    }

    fn publish_diagnostics(&self, uri: &Uri, version: Option<i32>, diagnostics: Vec<Diagnostic>) {
        let params = PublishDiagnosticsParams {
            uri: uri.clone(),
            diagnostics,
            version,
        };
        let _ = self
            .connection
            .sender
            .send(Message::Notification(Notification::new(
                "textDocument/publishDiagnostics".to_string(),
                serde_json::to_value(params).unwrap(),
            )));
    }

    fn handle_hover(&mut self, req: Request) {
        let params: HoverParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid hover params: {e}"));
                return;
            }
        };
        let uri = params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;

        if nestpkg::is_nestpkg_uri(&uri) {
            let result = self
                .text_at(&uri)
                .and_then(|text| nestpkg::get_hover(&uri, text, position));
            self.connection
                .sender
                .send(Message::Response(Response::new_ok(
                    req.id,
                    serde_json::to_value(result).unwrap(),
                )));
            return;
        }
        let result = self.cached_analysis(&uri).and_then(|analysis| {
            // noctivue-analyzer: hover reuses the import-aware analysis
            // cached at the last open/change, so `path:` deps don't
            // produce false unknowns at the hovered call site. Single-file
            // first; an imported name falls through to the cross-file card,
            // which names the defining file (a hover that cannot say where
            // a name comes from is half an answer for an import).
            let label = uri
                .as_str()
                .rsplit('/')
                .next()
                .unwrap_or("untitled.nv")
                .to_string();
            let position = line_position(position);
            get_hover(
                &analysis.resolved,
                &analysis.typed,
                &analysis.source,
                position,
                &label,
            )
            .or_else(|| {
                let disk = uri_to_fs_path(uri.as_str())?;
                hover_cross_file_at(
                    &disk,
                    &analysis.resolved,
                    &analysis.source,
                    position,
                    &package_roots_for(&uri),
                )
            })
            .map(|hover| hover_to_lsp(&analysis.source, hover))
        });

        self.connection
            .sender
            .send(Message::Response(Response::new_ok(
                req.id,
                serde_json::to_value(result).unwrap(),
            )));
    }

    fn handle_definition(&mut self, req: Request) {
        let params: GotoDefinitionParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid definition params: {e}"));
                return;
            }
        };
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .clone();
        // nestpkg files have no cross-file definitions: return null
        // instead of running the `.nv` resolver on manifest text.
        if nestpkg::is_nestpkg_uri(&uri) {
            let _ = self
                .connection
                .sender
                .send(Message::Response(Response::new_ok(
                    req.id,
                    serde_json::Value::Null,
                )));
            return;
        }
        let position = params.text_document_position_params.position;

        let result = self.cached_analysis(&uri).and_then(|analysis| {
            // noctivue-analyzer: goto reuses the cached import-aware
            // analysis; targets are name-only spans (see
            // `definition_name_span`). Cross-file (imports, flat dep uses,
            // stdlib) resolves through the module graph before falling
            // back to same-file.
            let roots = package_roots_for(&uri);
            let text = analysis.source.clone();
            let single = find_definition_at(
                &analysis.resolved,
                &analysis.typed,
                &analysis.source,
                line_position(position),
            );
            let ident = identifier_at(&text, position);
            // Cross-file first for imports and unknown names; same-file
            // locals/fields/variants never leave the file.
            let cross_first = match (&single, &ident) {
                (Some(def), _) => matches!(def.kind, compiler::analysis::DefinitionKind::Import),
                (None, Some(_)) => true,
                (None, None) => false,
            };
            if cross_first {
                if let Some(name) = ident {
                    if let Some(loc) =
                        self.cross_file_location(&uri, &analysis.resolved, &name, &roots)
                    {
                        return Some(loc);
                    }
                }
            }
            if let Some(def) = single {
                let name_span = definition_name_span(&analysis.source, &def);
                return Some(Location::new(
                    uri.clone(),
                    span_to_range(&analysis.source, &name_span),
                ));
            }
            None
        });

        // Index fallback: the graph could not see the target (for example a
        // package only reachable through the workspace index), but the index
        // may know the name through its import edges.
        let value = match result {
            Some(location) => serde_json::to_value(location),
            None => {
                let locations = self.index_definition_locations(&uri, position);
                if locations.is_empty() {
                    Ok(serde_json::Value::Null)
                } else {
                    serde_json::to_value(locations)
                }
            }
        }
        .unwrap_or(serde_json::Value::Null);
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(req.id, value)));
    }

    fn handle_type_definition(&mut self, req: Request) {
        let params: GotoDefinitionParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid typeDefinition params: {e}"));
                return;
            }
        };
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .clone();
        if nestpkg::is_nestpkg_uri(&uri) {
            let _ = self
                .connection
                .sender
                .send(Message::Response(Response::new_ok(
                    req.id,
                    serde_json::Value::Null,
                )));
            return;
        }
        let position = params.text_document_position_params.position;
        let result = self.cached_analysis(&uri).and_then(|analysis| {
            let roots = package_roots_for(&uri);
            let text = analysis.source.clone();
            // Expression type first (`user.name` → field type).
            let mut nominal = find_type_at(&analysis.typed, &text, line_position(position))
                .and_then(|ty| nominal_name_of(&ty));
            // Fallback: cursor on a type name itself (`User` in `-> User`).
            if nominal.is_none() {
                if let Some(ident) = identifier_at(&text, position) {
                    let is_type =
                        find_item_span(&analysis.resolved, &ident).is_some_and(|(kind, _, _)| {
                            matches!(
                                kind,
                                compiler::analysis::DefinitionKind::Struct
                                    | compiler::analysis::DefinitionKind::Enum
                                    | compiler::analysis::DefinitionKind::Trait
                            )
                        });
                    if is_type {
                        nominal = Some(ident);
                    }
                }
            }
            let name = nominal?;
            // Same-file first, then graph (deps, vendor/, stdlib).
            if let Some((_, span, _)) = find_item_span(&analysis.resolved, &name) {
                let range = span_to_range(&text, &name_span_in(&text, &span, &name));
                return Some(Location::new(uri.clone(), range));
            }
            self.cross_file_location(&uri, &analysis.resolved, &name, &roots)
        });
        // Index fallback, same contract as definition: only when the graph
        // found nothing.
        let value = match result {
            Some(location) => serde_json::to_value(location),
            None => {
                let locations = self.index_definition_locations(&uri, position);
                if locations.is_empty() {
                    Ok(serde_json::Value::Null)
                } else {
                    serde_json::to_value(locations)
                }
            }
        }
        .unwrap_or(serde_json::Value::Null);
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(req.id, value)));
    }

    fn handle_implementation(&mut self, req: Request) {
        let params: GotoDefinitionParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid implementation params: {e}"));
                return;
            }
        };
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .clone();
        if nestpkg::is_nestpkg_uri(&uri) {
            let _ = self
                .connection
                .sender
                .send(Message::Response(Response::new_ok(
                    req.id,
                    serde_json::Value::Null,
                )));
            return;
        }
        let position = params.text_document_position_params.position;
        let result: Vec<Location> = self
            .cached_analysis(&uri)
            .map(|analysis| {
                let roots = package_roots_for(&uri);
                let text = analysis.source.clone();
                let ident = identifier_at(&text, position).unwrap_or_default();
                let Some((trait_name, method)) =
                    find_trait_context(&analysis.resolved, &text, line_position(position), &ident)
                else {
                    return Vec::new();
                };
                let mut out = Vec::new();
                // Same-file impls.
                for span in
                    collect_impl_spans(&analysis.resolved, &text, &trait_name, method.as_deref())
                {
                    out.push(Location::new(uri.clone(), span_to_range(&text, &span)));
                }
                // Cross-file impls across the graph closure.
                out.extend(self.cross_file_impls(&uri, &trait_name, method.as_deref(), &roots));
                out
            })
            .unwrap_or_default();
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(
                req.id,
                serde_json::to_value(result).unwrap(),
            )));
    }

    /// Resolve `ident` through the module graph to a Location in another
    /// file (imports, flat dep uses, stdlib). Returns `None` when the name
    /// is same-file or unresolvable. Open documents shadow disk reads so
    /// unsaved edits still jump correctly.
    fn cross_file_location(
        &self,
        from_uri: &Uri,
        program: &compiler::ast::Program,
        ident: &str,
        roots: &[std::path::PathBuf],
    ) -> Option<Location> {
        let from_disk = uri_to_fs_path(from_uri.as_str())?;
        if !from_disk.is_file() {
            return None;
        }
        let (target_path, item) = find_cross_file_target(&from_disk, program, ident, roots)?;
        let (target_uri, target_text) = self.target_source(&target_path)?;
        match item {
            Some(item_name) => {
                let target_program = parse_resolved(&target_text);
                let (_, span, _) = find_item_span(&target_program, &item_name)?;
                let range =
                    span_to_range(&target_text, &name_span_in(&target_text, &span, &item_name));
                Some(Location::new(target_uri, range))
            }
            // `import pkg` (bare module, no item): jump to file start.
            None => Some(Location::new(
                target_uri,
                Range::new(Position::new(0, 0), Position::new(0, 0)),
            )),
        }
    }

    /// All cross-file `impl Trait` method locations (excludes the current file).
    fn cross_file_impls(
        &self,
        from_uri: &Uri,
        trait_name: &str,
        method: Option<&str>,
        roots: &[std::path::PathBuf],
    ) -> Vec<Location> {
        let Some(from_disk) = uri_to_fs_path(from_uri.as_str()) else {
            return Vec::new();
        };
        let Ok(graph) = compiler::modules::ModuleGraph::load_with(&[from_disk.clone()], roots)
        else {
            return Vec::new();
        };
        let canonical = from_disk.canonicalize().unwrap_or(from_disk);
        let mut out = Vec::new();
        for file in &graph.files {
            if file.path == canonical {
                continue;
            }
            let (uri, text) = match self.target_source(&file.path) {
                Some(t) => t,
                None => continue,
            };
            let program = parse_resolved(&text);
            for span in collect_impl_spans(&program, &text, trait_name, method) {
                out.push(Location::new(uri.clone(), span_to_range(&text, &span)));
            }
        }
        out
    }

    /// Target file URI + text: open-document state wins, else disk.
    fn target_source(&self, path: &std::path::Path) -> Option<(Uri, String)> {
        let uri_str = fs_path_to_uri(path);
        let uri: Uri = uri_str.parse().ok()?;
        if let Some(doc) = self.documents.get(&uri) {
            return Some((uri, doc.text.clone()));
        }
        let text = std::fs::read_to_string(path).ok()?;
        Some((uri, text))
    }

    fn handle_completion(&mut self, req: Request) {
        let params: CompletionParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid completion params: {e}"));
                return;
            }
        };
        let uri = params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;

        if nestpkg::is_nestpkg_uri(&uri) {
            let result = self
                .text_at(&uri)
                .map(|text| nestpkg::get_completions(&uri, text, position))
                .unwrap_or_default();
            self.connection
                .sender
                .send(Message::Response(Response::new_ok(
                    req.id,
                    serde_json::to_value(result).unwrap(),
                )));
            return;
        }
        let result: Vec<CompletionItem> = self
            .cached_analysis(&uri)
            .map(|analysis| {
                get_completions(&analysis.resolved)
                    .into_iter()
                    .map(completion_to_lsp)
                    .collect()
            })
            .unwrap_or_default();

        self.connection
            .sender
            .send(Message::Response(Response::new_ok(
                req.id,
                serde_json::to_value(result).unwrap(),
            )));
    }

    fn send_error(&self, id: lsp_server::RequestId, message: String) {
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_err(
                id,
                lsp_server::ErrorCode::InternalError as i32,
                message,
            )));
    }

    fn text_at(&self, uri: &Uri) -> Option<&str> {
        self.documents.get(uri).map(|doc| doc.text.as_str())
    }

    fn handle_references(&mut self, req: Request) {
        let params: ReferenceParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid references params: {e}"));
                return;
            }
        };
        let uri = params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;
        let result = self
            .text_at(&uri)
            .map(|text| {
                let word = word_at(text, position);
                occurrences(text, &word)
                    .into_iter()
                    .map(|range| Location::new(uri.clone(), range))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(
                req.id,
                serde_json::to_value(result).unwrap(),
            )));
    }

    fn handle_rename(&mut self, req: Request) {
        let params: RenameParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid rename params: {e}"));
                return;
            }
        };
        let uri = params.text_document_position.text_document.uri;
        let result = self.text_at(&uri).map(|text| {
            let old = word_at(text, params.text_document_position.position);
            let edits = occurrences(text, &old)
                .into_iter()
                .map(|range| TextEdit {
                    range,
                    new_text: params.new_name.clone(),
                })
                .collect();
            WorkspaceEdit {
                changes: Some(HashMap::from([(uri.clone(), edits)])),
                ..Default::default()
            }
        });
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(
                req.id,
                serde_json::to_value(result).unwrap(),
            )));
    }

    fn handle_document_symbols(&mut self, req: Request) {
        let params: DocumentSymbolParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid document symbols params: {e}"));
                return;
            }
        };
        let uri = params.text_document.uri;
        let result = self
            .text_at(&uri)
            .map(|text| {
                if nestpkg::is_nestpkg_uri(&uri) {
                    return nestpkg::document_symbols(&uri, text);
                }
                document_symbols(text)
            })
            .unwrap_or_default();
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(
                req.id,
                serde_json::to_value(result).unwrap(),
            )));
    }

    fn handle_workspace_symbols(&mut self, req: Request) {
        let params: WorkspaceSymbolParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid workspace symbols params: {e}"));
                return;
            }
        };
        let query = params.query;
        let mut result = Vec::new();
        match self.index_symbols(&query) {
            // Index-backed: covers files that were never opened.
            Some(symbols) => {
                for symbol in &symbols {
                    if let Some(info) = self.symbol_information(symbol) {
                        result.push(info);
                    }
                }
            }
            // Index not ready yet: keep the open-document scan.
            None => {
                let query = query.to_lowercase();
                for (uri, doc) in &self.documents {
                    for symbol in document_symbols_for_uri(uri, &doc.text) {
                        if symbol.name.to_lowercase().contains(&query) {
                            result.push(SymbolInformation {
                                name: symbol.name,
                                kind: symbol.kind,
                                tags: None,
                                deprecated: None,
                                location: Location::new(uri.clone(), symbol.range),
                                container_name: None,
                            });
                        }
                    }
                }
            }
        }
        let value = serde_json::to_value(result).unwrap_or(serde_json::Value::Null);
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(req.id, value)));
    }

    fn handle_formatting(&mut self, req: Request) {
        let params: DocumentFormattingParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid formatting params: {e}"));
                return;
            }
        };
        let uri = params.text_document.uri;
        let result = self
            .text_at(&uri)
            .map(|text| {
                if nestpkg::is_nestpkg_uri(&uri) {
                    return nestpkg::formatting(&uri, text);
                }
                let formatted = text
                    .lines()
                    .map(|line| line.trim_end())
                    .collect::<Vec<_>>()
                    .join("\n")
                    + "\n";
                vec![TextEdit {
                    range: full_range(text),
                    new_text: formatted,
                }]
            })
            .unwrap_or_default();
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(
                req.id,
                serde_json::to_value(result).unwrap(),
            )));
    }

    fn handle_semantic_tokens(&mut self, req: Request) {
        let params: SemanticTokensParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid semantic token params: {e}"));
                return;
            }
        };
        let uri = params.text_document.uri;
        // nestpkg coloring comes from the TextMate grammar; the `.nv`
        // lexer would mis-tokenize manifest text, so return empty.
        let data = self
            .text_at(&uri)
            .map(|text| {
                if nestpkg::is_nestpkg_uri(&uri) {
                    return Vec::new();
                }
                semantic_tokens(text)
            })
            .unwrap_or_default();
        let result = SemanticTokensResult::Tokens(SemanticTokens {
            result_id: None,
            data,
        });
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(
                req.id,
                serde_json::to_value(result).unwrap(),
            )));
    }

    fn handle_semantic_tokens_range(&mut self, req: Request) {
        let params: SemanticTokensRangeParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid semantic token range params: {e}"));
                return;
            }
        };
        let uri = params.text_document.uri;
        if nestpkg::is_nestpkg_uri(&uri) {
            let result = SemanticTokensRangeResult::Tokens(SemanticTokens {
                result_id: None,
                data: Vec::new(),
            });
            let _ = self
                .connection
                .sender
                .send(Message::Response(Response::new_ok(
                    req.id,
                    serde_json::to_value(result).unwrap(),
                )));
            return;
        }
        let range = params.range;
        let data = self
            .text_at(&uri)
            .map(|text| semantic_tokens_in_range(text, range))
            .unwrap_or_default();
        let result = SemanticTokensRangeResult::Tokens(SemanticTokens {
            result_id: None,
            data,
        });
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(
                req.id,
                serde_json::to_value(result).unwrap(),
            )));
    }

    fn handle_shutdown(&mut self, req: Request) {
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(
                req.id,
                serde_json::Value::Null,
            )));
    }

    fn handle_signature_help(&mut self, req: Request) {
        let params: SignatureHelpParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid signature help params: {e}"));
                return;
            }
        };
        let uri = params.text_document_position_params.text_document.uri;
        let result = self.text_at(&uri).and_then(|text| {
            let prefix = text_before(text, params.text_document_position_params.position);
            let name = prefix.rsplit_once('(')?.1.split_whitespace().last()?;
            let signatures = [
                ("print(value: String)", "Prints without a trailing newline."),
                ("println(value: String)", "Prints with a trailing newline."),
                (
                    "assert(condition: Bool, message: String)",
                    "Panics when condition is false.",
                ),
            ];
            signatures
                .iter()
                .find(|(sig, _)| sig.starts_with(name))
                .map(|(sig, doc)| SignatureHelp {
                    signatures: vec![SignatureInformation {
                        label: (*sig).into(),
                        documentation: Some(Documentation::String((*doc).into())),
                        parameters: None,
                        active_parameter: None,
                    }],
                    active_signature: Some(0),
                    active_parameter: Some(0),
                })
        });
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(
                req.id,
                serde_json::to_value(result).unwrap(),
            )));
    }

    fn handle_code_action(&mut self, req: Request) {
        let _params: CodeActionParams = match serde_json::from_value(req.params) {
            Ok(p) => p,
            Err(e) => {
                self.send_error(req.id, format!("Invalid code action params: {e}"));
                return;
            }
        };
        let result: Vec<CodeActionOrCommand> = Vec::new();
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(
                req.id,
                serde_json::to_value(result).unwrap(),
            )));
    }
}

fn text_before(text: &str, position: Position) -> String {
    text.lines()
        .take(position.line as usize + 1)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Word (ASCII identifier run) under an LSP position.
///
/// The position is UTF-16 based, so it must be converted to a byte offset
/// first: treating `position.character` as a byte index panics on lines
/// with non-ASCII text before the cursor (e.g. `café`). A position past
/// the last line yields an empty word.
fn word_at(text: &str, position: Position) -> String {
    let index = LineIndex::new(text);
    let Some(byte) = index.position_to_byte(text, position) else {
        return String::new();
    };
    let bytes = text.as_bytes();
    let mut start = byte;
    let mut end = byte;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    text.get(start..end).unwrap_or("").to_string()
}

/// Byte offset → LSP position (UTF-16 code units, not bytes/chars).
fn position_at(text: &str, offset: usize) -> Position {
    LineIndex::new(text).byte_to_position(text, offset)
}

fn full_range(text: &str) -> Range {
    LineIndex::new(text).byte_range_to_range(text, 0, text.len())
}

/// Build artifacts (`.nvc`) and IR dumps (`.nvir`) share the `.nv`
/// language outright — same grammar, same analysis path — with exactly
/// one tweak: no diagnostics (see `analyze_and_publish`). Query
/// parameters are ignored the same way, so `?v=2`-style URIs route
/// identically.
fn is_artifact_uri(uri: &Uri) -> bool {
    let s = uri.as_str();
    let path = s.split('?').next().unwrap_or(s);
    path.ends_with(".nvir") || path.ends_with(".nvc")
}

/// Fire-and-forget `window/logMessage` notification.
fn log_message(sender: &crossbeam_channel::Sender<Message>, typ: i64, message: String) {
    let _ = sender.send(Message::Notification(Notification::new(
        "window/logMessage".to_string(),
        serde_json::json!({ "type": typ, "message": message }),
    )));
}

/// Canonical path, falling back to canonicalizing the parent and keeping the
/// file name: a deleted file cannot canonicalize itself but must still
/// compare equal to entries stored while it existed.
fn normalize_path(path: &Path) -> PathBuf {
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
fn analysis_path(uri: &Uri) -> String {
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
/// - The content store is NOT supplied. Its layout lives in the
///   toolchain (`noct-cli/src/store.rs`), not the compiler or the shared
///   `nestpkg` crate, and duplicating that XDG/`NOCT_STORE` logic here
///   would be a second source of truth that drifts. An import that
///   resolves only through the store can still show a false `E0101` in
///   the editor; `noct get` (or a committed `vendor/`) avoids it.
/// - Path dependencies are read from the nearest `nestpkg.nvpm`, walking
///   up from the file, which is the same project the CLI resolves against.
fn package_roots_for(uri: &Uri) -> Vec<PathBuf> {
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
fn nearest_manifest_dir(start: &Path) -> Option<PathBuf> {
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
fn path_dependency_roots(manifest_dir: &Path) -> Vec<PathBuf> {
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

/// Index symbol kind → LSP symbol kind (workspace symbols).
fn index_symbol_kind(kind: noct_index::SymbolKind) -> SymbolKind {
    use noct_index::SymbolKind as IndexKind;
    match kind {
        IndexKind::Function => SymbolKind::FUNCTION,
        IndexKind::Task => SymbolKind::EVENT,
        IndexKind::Struct => SymbolKind::STRUCT,
        IndexKind::Field => SymbolKind::FIELD,
        IndexKind::Enum => SymbolKind::ENUM,
        IndexKind::Variant => SymbolKind::ENUM_MEMBER,
        IndexKind::Trait => SymbolKind::INTERFACE,
        IndexKind::Method => SymbolKind::METHOD,
        IndexKind::Impl => SymbolKind::OBJECT,
        IndexKind::Const => SymbolKind::CONSTANT,
        IndexKind::Static => SymbolKind::VARIABLE,
        IndexKind::Mod => SymbolKind::MODULE,
        IndexKind::Import | IndexKind::ReExport => SymbolKind::MODULE,
        IndexKind::Other => SymbolKind::OBJECT,
    }
}

fn occurrences(text: &str, word: &str) -> Vec<Range> {
    if word.is_empty() {
        return Vec::new();
    }
    text.match_indices(word)
        .filter(|(offset, _)| {
            let before = text[..*offset].chars().next_back();
            let after = text[*offset + word.len()..].chars().next();
            before.map_or(true, |c| !c.is_alphanumeric() && c != '_')
                && after.map_or(true, |c| !c.is_alphanumeric() && c != '_')
        })
        .map(|(offset, found)| {
            Range::new(
                position_at(text, offset),
                position_at(text, offset + found.len()),
            )
        })
        .collect()
}

fn document_symbols(text: &str) -> Vec<DocumentSymbol> {
    let program = parse_resolved(text);
    let mut symbols = Vec::new();
    for import in &program.imports {
        let name = import
            .alias
            .clone()
            .or_else(|| import.path.last().cloned())
            .unwrap_or_else(|| import.path.join("."));
        symbols.push(ast_symbol(
            text,
            &name,
            SymbolKind::MODULE,
            &import.span,
            &import.span,
            None,
            Vec::new(),
        ));
    }
    append_item_symbols(text, &program.items, &mut symbols);
    symbols
}

fn document_symbols_for_uri(uri: &Uri, text: &str) -> Vec<DocumentSymbol> {
    if nestpkg::is_nestpkg_uri(uri) {
        nestpkg::document_symbols(uri, text)
    } else {
        document_symbols(text)
    }
}

fn ast_symbol(
    text: &str,
    name: &str,
    kind: SymbolKind,
    range_span: &compiler::diagnostics::Span,
    selection_span: &compiler::diagnostics::Span,
    detail: Option<String>,
    children: Vec<DocumentSymbol>,
) -> DocumentSymbol {
    DocumentSymbol {
        name: name.to_string(),
        detail,
        kind,
        tags: None,
        deprecated: None,
        range: span_to_range(text, range_span),
        selection_range: span_to_range(text, selection_span),
        children: if children.is_empty() {
            None
        } else {
            Some(children)
        },
    }
}

fn append_item_symbols(
    text: &str,
    items: &[compiler::ast::Item],
    symbols: &mut Vec<DocumentSymbol>,
) {
    use compiler::ast::Item;
    for item in items {
        match item {
            Item::BareDecl(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::OBJECT,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                None,
                Vec::new(),
            )),
            Item::Function(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::FUNCTION,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                Some(function_detail(&decl.params, decl.return_ty.as_ref())),
                Vec::new(),
            )),
            Item::Task(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::EVENT,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                Some(function_detail(&decl.params, None)),
                Vec::new(),
            )),
            Item::Struct(decl) => {
                let children = decl
                    .fields
                    .iter()
                    .map(|field| {
                        ast_symbol(
                            text,
                            &field.name,
                            SymbolKind::FIELD,
                            &field.span,
                            &name_span_in(text, &field.span, &field.name),
                            Some(compiler::ast::type_expr_to_string(&field.ty)),
                            Vec::new(),
                        )
                    })
                    .collect();
                symbols.push(ast_symbol(
                    text,
                    &decl.name,
                    SymbolKind::STRUCT,
                    &decl.span,
                    &name_span_in(text, &decl.span, &decl.name),
                    None,
                    children,
                ));
            }
            Item::Enum(decl) => {
                let children = decl
                    .variants
                    .iter()
                    .map(|variant| {
                        ast_symbol(
                            text,
                            &variant.name,
                            SymbolKind::ENUM_MEMBER,
                            &variant.span,
                            &name_span_in(text, &variant.span, &variant.name),
                            None,
                            Vec::new(),
                        )
                    })
                    .collect();
                symbols.push(ast_symbol(
                    text,
                    &decl.name,
                    SymbolKind::ENUM,
                    &decl.span,
                    &name_span_in(text, &decl.span, &decl.name),
                    None,
                    children,
                ));
            }
            Item::Trait(decl) => {
                let children = decl
                    .members
                    .iter()
                    .map(|member| {
                        ast_symbol(
                            text,
                            &member.name,
                            SymbolKind::METHOD,
                            &member.span,
                            &name_span_in(text, &member.span, &member.name),
                            Some(function_detail(&member.params, member.return_ty.as_ref())),
                            Vec::new(),
                        )
                    })
                    .collect();
                symbols.push(ast_symbol(
                    text,
                    &decl.name,
                    SymbolKind::INTERFACE,
                    &decl.span,
                    &name_span_in(text, &decl.span, &decl.name),
                    None,
                    children,
                ));
            }
            Item::Impl(decl) => {
                let type_name = compiler::ast::type_expr_to_string(&decl.ty);
                let children = decl
                    .methods
                    .iter()
                    .map(|method| {
                        ast_symbol(
                            text,
                            &method.name,
                            SymbolKind::METHOD,
                            &method.span,
                            &name_span_in(text, &method.span, &method.name),
                            Some(function_detail(&method.params, method.return_ty.as_ref())),
                            Vec::new(),
                        )
                    })
                    .collect();
                symbols.push(ast_symbol(
                    text,
                    &format!("impl {type_name}"),
                    SymbolKind::OBJECT,
                    &decl.span,
                    &decl.ty.span(),
                    None,
                    children,
                ));
            }
            Item::Const(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::CONSTANT,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                Some(compiler::ast::type_expr_to_string(&decl.ty)),
                Vec::new(),
            )),
            Item::Static(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::VARIABLE,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                Some(format!(
                    "static{} {}",
                    if decl.mutable { " mut" } else { "" },
                    compiler::ast::type_expr_to_string(&decl.ty)
                )),
                Vec::new(),
            )),
            Item::Mod(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::MODULE,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                None,
                Vec::new(),
            )),
            Item::Export(inner) => append_item_symbols(text, std::slice::from_ref(inner), symbols),
            Item::ReExport(import) => {
                let name = import
                    .alias
                    .clone()
                    .or_else(|| import.path.last().cloned())
                    .unwrap_or_else(|| import.path.join("."));
                symbols.push(ast_symbol(
                    text,
                    &name,
                    SymbolKind::MODULE,
                    &import.span,
                    &import.span,
                    None,
                    Vec::new(),
                ));
            }
            Item::Derive(_) | Item::ExportAll(_) | Item::ExportAllExcept(_) => {}
        }
    }
}

fn function_detail(
    params: &[compiler::ast::Param],
    return_ty: Option<&compiler::ast::TypeExpr>,
) -> String {
    let params = params
        .iter()
        .map(|param| {
            format!(
                "{}: {}",
                param.name,
                compiler::ast::type_expr_to_string(&param.ty)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    match return_ty {
        Some(ty) => format!("({params}) -> {}", compiler::ast::type_expr_to_string(ty)),
        None => format!("({params})"),
    }
}

struct AbsoluteToken {
    line: u32,
    start: u32,
    length: u32,
    token_type: u32,
}

fn absolute_tokens(text: &str) -> Vec<AbsoluteToken> {
    use compiler::lexer::Token;

    // Lex with the real compiler frontend so token boundaries and kinds are
    // exact. Anything the lexer cannot classify (operators, punctuation) is
    // deliberately left without a semantic token so the TextMate grammar
    // keeps painting it.
    let mut sink = compiler::diagnostics::DiagnosticSink::new();
    let spanned = compiler::lexer::lex(text, &mut sink);

    // Line start byte offsets (LF/CRLF aware) for UTF-16 conversion below.
    let index = LineIndex::new(text);

    let mut tokens = Vec::new();
    for st in &spanned {
        let token_type = match &st.node {
            Token::Indent | Token::Dedent | Token::Newline | Token::Eof => continue,
            // Core (§7.1), type/system (§7.2), memory (§7.3) and reserved (§7.4)
            // keywords all render as `keyword` (legend index 4).
            Token::As
            | Token::Async
            | Token::Await
            | Token::Break
            | Token::Const
            | Token::Continue
            | Token::Else
            | Token::Export
            | Token::For
            | Token::If
            | Token::Import
            | Token::In
            | Token::Let
            | Token::Loop
            | Token::Match
            | Token::Mod
            | Token::Return
            | Token::Use
            | Token::Var
            | Token::While
            | Token::Derive
            | Token::Enum
            | Token::Fn
            | Token::Impl
            | Token::Struct
            | Token::Trait
            | Token::Type
            | Token::Unsafe
            | Token::Owned
            | Token::Borrow
            | Token::Managed
            | Token::Weak
            | Token::Unowned
            | Token::Task
            | Token::Actor
            | Token::Defer
            | Token::Extern
            | Token::Macro
            | Token::Native
            | Token::Operator
            | Token::Protocol
            | Token::Reflect
            | Token::Spawn
            | Token::Static
            | Token::Where
            | Token::Yield
            | Token::True
            | Token::False
            | Token::BoolLit(_) => 4,
            Token::Ident(name) => {
                let is_type = name.chars().next().is_some_and(|c| c.is_uppercase());
                // Function when the identifier is applied: the next non-blank
                // character on the same line is `(`. Covers both definitions
                // (`fn add(`) and calls (`println(`/ `obj.method(`).
                let mut is_call = false;
                if !is_type {
                    if let Some(rest) = text.get(st.span.end.min(text.len())..) {
                        let mut chars = rest.chars();
                        while matches!(chars.clone().next(), Some(' ' | '\t')) {
                            chars.next();
                        }
                        is_call = matches!(chars.next(), Some('('));
                    }
                }
                if is_call {
                    2
                } else if is_type {
                    1
                } else {
                    3
                }
            }
            Token::IntLit(_) | Token::FloatLit(_) => 6,
            Token::CharLit(_)
            | Token::StringLit(_)
            | Token::InterpStart(_)
            | Token::InterpMiddle(_)
            | Token::InterpEnd(_) => 5,
            Token::LineComment(_)
            | Token::BlockComment(_)
            | Token::DocComment(_)
            | Token::ModDocComment(_) => 7,
            // Operators & punctuation: no semantic token (TextMate paints them).
            _ => continue,
        };
        push_span_fragments(
            text,
            &index,
            st.span.start,
            st.span.end,
            token_type,
            &mut tokens,
        );
    }
    tokens
}

/// Emit one [`AbsoluteToken`] per line covered by the byte range
/// `[start, end)`. Semantic tokens must not span lines, so block comments
/// and multi-line strings are split into per-line fragments.
///
/// `AbsoluteToken::start`/`length` are UTF-16 code units relative to the
/// line start, as the protocol requires; computing them in bytes drifts
/// highlighting after every non-ASCII character on the line.
fn push_span_fragments(
    text: &str,
    index: &LineIndex,
    start: usize,
    end: usize,
    token_type: u32,
    out: &mut Vec<AbsoluteToken>,
) {
    let start = start.min(text.len());
    let end = end.min(text.len()).max(start);
    if end == start {
        return;
    }
    let mut line = index.line_of(start);
    while let Some(line_start) = index.line_start(line) {
        if line_start >= end {
            break;
        }
        let Some(line_end) = index.line_content_end(text, line) else {
            break;
        };
        let seg_start = start.max(line_start);
        let seg_end = end.min(line_end);
        if seg_end > seg_start {
            let start_col = index.byte_to_position(text, seg_start).character;
            let end_col = index.byte_to_position(text, seg_end).character;
            out.push(AbsoluteToken {
                line: line as u32,
                start: start_col,
                length: end_col.saturating_sub(start_col),
                token_type,
            });
        }
        line += 1;
    }
}

/// Encode absolute tokens as protocol deltas. `start`/`length` are already
/// UTF-16 code units from [`push_span_fragments`].
fn encode_tokens(absolute: &[AbsoluteToken]) -> Vec<SemanticToken> {
    let mut tokens = Vec::with_capacity(absolute.len());
    let mut previous_line = 0u32;
    let mut previous_start = 0u32;
    for (i, tok) in absolute.iter().enumerate() {
        let (delta_line, delta_start) = if i == 0 {
            (tok.line, tok.start)
        } else {
            let dl = tok.line - previous_line;
            let ds = if dl == 0 {
                tok.start - previous_start
            } else {
                tok.start
            };
            (dl, ds)
        };
        tokens.push(SemanticToken {
            delta_line,
            delta_start,
            length: tok.length,
            token_type: tok.token_type,
            token_modifiers_bitset: 0,
        });
        previous_line = tok.line;
        previous_start = tok.start;
    }
    tokens
}

fn semantic_tokens(text: &str) -> Vec<SemanticToken> {
    encode_tokens(&absolute_tokens(text))
}

fn semantic_tokens_in_range(text: &str, range: Range) -> Vec<SemanticToken> {
    let all = absolute_tokens(text);
    let filtered: Vec<AbsoluteToken> = all
        .into_iter()
        .filter(|tok| {
            if tok.line < range.start.line || tok.line > range.end.line {
                return false;
            }
            if tok.line == range.start.line && tok.start + tok.length <= range.start.character {
                return false;
            }
            if tok.line == range.end.line && tok.start >= range.end.character {
                return false;
            }
            true
        })
        .collect();
    encode_tokens(&filtered)
}

fn main() -> Result<()> {
    let (connection, io_threads) = Connection::stdio();
    let mut server = ServerState::new(connection);
    let result = server.run();
    io_threads.join().unwrap();
    result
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
    fn index_symbol_kinds_map_to_lsp_kinds() {
        assert_eq!(
            index_symbol_kind(noct_index::SymbolKind::Struct),
            SymbolKind::STRUCT
        );
        assert_eq!(
            index_symbol_kind(noct_index::SymbolKind::Variant),
            SymbolKind::ENUM_MEMBER
        );
        assert_eq!(
            index_symbol_kind(noct_index::SymbolKind::Trait),
            SymbolKind::INTERFACE
        );
        assert_eq!(
            index_symbol_kind(noct_index::SymbolKind::Import),
            SymbolKind::MODULE
        );
    }
}

#[cfg(test)]
mod artifact_tests {
    use super::*;

    fn uri(path: &str) -> Uri {
        path.parse().unwrap()
    }

    #[test]
    fn artifacts_route_quietly_but_stay_on_the_nv_path() {
        assert!(is_artifact_uri(&uri("file:///pkg/app.nvir")));
        assert!(is_artifact_uri(&uri("file:///pkg/app.nvc")));
        // Query strings must not change routing.
        assert!(is_artifact_uri(&uri("file:///pkg/app.nvc?v=2")));
        // Everything else is untouched: manifests, locks, sources,
        // and lookalike suffixes that must NOT match.
        assert!(!is_artifact_uri(&uri("file:///p/nestpkg.nvpm")));
        assert!(!is_artifact_uri(&uri("file:///p/nestpkg.lock")));
        assert!(!is_artifact_uri(&uri("file:///p/main.nv")));
        assert!(!is_artifact_uri(&uri("file:///p/nvc.rs")));
        assert!(!is_artifact_uri(&uri("file:///p/anvir.nv")));
    }
}

#[cfg(test)]
mod utf16_tests {
    use super::*;

    #[test]
    fn word_at_converts_utf16_columns_to_bytes() {
        // `😀` is 2 UTF-16 units but 4 bytes. A byte-index implementation
        // panics when the column lands inside it (columns 4 and 6 here).
        let text = "// 😀 add\n";
        assert_eq!(word_at(text, Position::new(0, 4)), "");
        assert_eq!(word_at(text, Position::new(0, 6)), "add");
    }

    #[test]
    fn semantic_token_columns_are_utf16_code_units() {
        let text = "fn f():\n    let s: String = \"😀\" // tail\n";
        let absolute = absolute_tokens(text);
        let Some(comment) = absolute.iter().find(|t| t.token_type == 7) else {
            panic!("no comment token");
        };
        let Some(line) = text.lines().nth(1) else {
            panic!("no second line");
        };
        let Some(comment_byte) = line.find("//") else {
            panic!("no comment marker");
        };
        // The emoji is 4 bytes but 2 UTF-16 units, so byte columns and
        // UTF-16 columns differ by 2 after it.
        assert_eq!(comment.line, 1);
        assert_eq!(comment.start, crate::text::utf16_len(&line[..comment_byte]));
        assert_eq!(
            comment.length,
            crate::text::utf16_len(&line[comment_byte..])
        );
    }
}
