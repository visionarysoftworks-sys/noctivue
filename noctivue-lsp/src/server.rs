//! Server shell: [`ServerState`], capabilities, request/notification
//! dispatch and the `shutdown`/`exit` lifecycle.
//!
//! Boundary: this module owns the connection, the dispatch tables and the
//! analysis/publish helpers every handler shares. It implements no language
//! feature itself - `handlers/*` does. Document state lives in
//! [`crate::documents`], workspace-scoped state in [`crate::workspace`];
//! handlers reach both through the `pub(crate)` fields of [`ServerState`].

use std::path::Path;

use anyhow::Result;
use compiler::analysis::{analyze_file_with_roots, AnalysisResult};
use lsp_server::{
    Connection, ErrorCode, Message, Notification, Request, RequestId, Response, ResponseKind,
};
use lsp_types::*;

use crate::convert::{diagnostic_to_lsp, fs_path_to_uri};
use crate::documents::Documents;
use crate::nestpkg;
use crate::workspace::{self, Workspace};

/// Bump on every behavior-changing server release so the
/// `window/logMessage` beacon in the client's Output panel identifies the
/// running binary.
///
/// Engine: `noctivue-analyzer`. The beacon keeps the `noctivue-lsp` binary
/// name in parentheses so old Output-panel filters still match.
const SERVER_VERSION: &str = "0.0.15-m1-m6";

/// Files the server asks the client to watch (dynamic registration). The
/// extension registers the same set statically, so a client without dynamic
/// registration keeps sending `workspace/didChangeWatchedFiles`.
const WATCHED_FILE_GLOBS: [&str; 4] = [
    "**/*.nv",
    "**/*.nvpm",
    "**/nestpkg.lock",
    "**/nestpkg.workspace",
];

/// A server-initiated request whose response is routed by
/// [`ServerState::handle_response`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingRequest {
    /// `workspace/configuration`: the client's `noctivue` settings section.
    Configuration,
    /// `client/registerCapability`: watched-file notifications.
    WatchedFilesRegistration,
}

pub(crate) struct ServerState {
    pub(crate) connection: Connection,
    pub(crate) documents: Documents,
    pub(crate) capabilities: ServerCapabilities,
    pub(crate) workspace: Workspace,
    /// Client capabilities from `initialize`, kept for feature gating
    /// (pull diagnostics, `workspace/configuration`, dynamic registration).
    client_capabilities: ClientCapabilities,
    /// Server-initiated requests awaiting a client response, by id. The
    /// message loop keeps running while a response is outstanding; it is
    /// matched (or ignored) when it arrives.
    pending_requests: Vec<(RequestId, PendingRequest)>,
    /// Monotonic id source for server-initiated requests. String ids keep
    /// them visibly distinct from client ids in logs and protocol traces.
    next_server_request_id: u64,
    /// The client declared `textDocument.diagnostic`: diagnostics are pulled
    /// instead of pushed for this session.
    pull_diagnostics: bool,
    /// Set by the `shutdown` request. Afterwards every request is answered
    /// with `InvalidRequest` and notifications are ignored (except `exit`),
    /// as the protocol requires.
    shutdown_requested: bool,
}

impl ServerState {
    pub(crate) fn new(connection: Connection) -> Self {
        Self {
            connection,
            documents: Documents::new(),
            capabilities: server_capabilities(),
            workspace: Workspace::new(),
            client_capabilities: ClientCapabilities::default(),
            pending_requests: Vec::new(),
            next_server_request_id: 0,
            pull_diagnostics: false,
            shutdown_requested: false,
        }
    }

    pub(crate) fn run(&mut self) -> Result<()> {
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
        self.send_ok(init_id, serde_json::to_value(init_response)?);

        // Wait for the `initialized` notification; `exit` is honored even
        // before it (non-zero: no shutdown happened).
        loop {
            match self.connection.receiver.recv()? {
                Message::Notification(notif) if notif.method == "initialized" => break,
                Message::Notification(notif) if notif.method == "exit" => {
                    std::process::exit(EXIT_WITHOUT_SHUTDOWN);
                }
                _ => {}
            }
        }

        // Pull settings / register watchers now that the client is ready.
        // Both are fire-and-forget requests: the loop below stays
        // responsive while the client prepares the answers.
        self.on_initialized();

        // Build the workspace index off the message loop (never blocks
        // requests; they use it only once it is ready).
        self.workspace.start_index_build(&self.connection.sender);

        // Version beacon: proves in the client's Output panel exactly which
        // engine binary is answering requests. Engine name first, binary in
        // parens for back-compat with old Output-panel filters.
        log_message(
            &self.connection.sender,
            3,
            format!("noctivue-analyzer {SERVER_VERSION} ready (noctivue-lsp)"),
        );

        loop {
            match self.connection.receiver.recv()? {
                Message::Request(req) => self.handle_request(req)?,
                Message::Notification(notif) => self.handle_notification(notif)?,
                Message::Response(response) => self.handle_response(response),
            }
        }
    }

    fn wait_for_initialize(&mut self) -> Result<(InitializeParams, RequestId)> {
        loop {
            match self.connection.receiver.recv()? {
                Message::Request(req) if req.method == "initialize" => {
                    let params: InitializeParams = serde_json::from_value(req.params)?;
                    return Ok((params, req.id));
                }
                Message::Notification(notif) if notif.method == "exit" => {
                    std::process::exit(EXIT_WITHOUT_SHUTDOWN);
                }
                _ => {}
            }
        }
    }

    /// Keep what later features need from `initialize`: workspace folders,
    /// extension settings and client capabilities. Clients without workspace
    /// folders (or options) behave exactly as before; a client without
    /// `textDocument.diagnostic` keeps the push model.
    #[allow(deprecated)] // `root_uri` is the pre-workspace-folders fallback.
    fn capture_initialize_params(&mut self, params: InitializeParams) {
        let InitializeParams {
            workspace_folders,
            root_uri,
            initialization_options,
            capabilities,
            ..
        } = params;
        self.client_capabilities = capabilities;
        self.pull_diagnostics = self.client_declares_pull_diagnostics();
        if self.pull_diagnostics {
            // Advertised only to clients that can pull: a client without
            // `textDocument.diagnostic` would ignore the capability, and
            // push diagnostics remain the only channel for it.
            self.capabilities.diagnostic_provider =
                Some(DiagnosticServerCapabilities::Options(DiagnosticOptions {
                    identifier: Some("noctivue".to_string()),
                    inter_file_dependencies: true,
                    workspace_diagnostics: true,
                    work_done_progress_options: WorkDoneProgressOptions::default(),
                }));
        }
        self.workspace
            .configure(workspace_folders, root_uri, initialization_options);
    }

    // ── Client capabilities ────────────────────────────────────────────────

    /// `textDocument.diagnostic` present: the client can pull diagnostics.
    fn client_declares_pull_diagnostics(&self) -> bool {
        self.client_capabilities
            .text_document
            .as_ref()
            .is_some_and(|text_document| text_document.diagnostic.is_some())
    }

    /// The client supports `workspace/configuration` requests.
    fn client_supports_configuration(&self) -> bool {
        self.client_capabilities
            .workspace
            .as_ref()
            .and_then(|workspace| workspace.configuration)
            == Some(true)
    }

    /// The client supports dynamic registration of watched files.
    fn client_supports_dynamic_watched_files(&self) -> bool {
        self.client_capabilities
            .workspace
            .as_ref()
            .and_then(|workspace| workspace.did_change_watched_files.as_ref())
            .and_then(|watched| watched.dynamic_registration)
            == Some(true)
    }

    // ── Server-initiated requests ──────────────────────────────────────────

    /// After `initialized`: pull settings when the client supports
    /// `workspace/configuration`, and register watched files when it
    /// supports dynamic registration. Responses are routed later by
    /// [`Self::handle_response`]; nothing here waits for them.
    fn on_initialized(&mut self) {
        if self.client_supports_configuration() {
            self.request_configuration();
        }
        if self.client_supports_dynamic_watched_files() {
            self.register_watched_files();
        }
    }

    fn send_server_request(
        &mut self,
        method: &str,
        params: serde_json::Value,
        pending: PendingRequest,
    ) {
        let id = RequestId::from(format!("noctivue-{}", self.next_server_request_id));
        self.next_server_request_id += 1;
        self.pending_requests.push((id.clone(), pending));
        let _ = self.connection.sender.send(Message::Request(Request {
            id,
            method: method.to_string(),
            params,
        }));
    }

    /// Ask the client for the `noctivue` settings section.
    fn request_configuration(&mut self) {
        let params = ConfigurationParams {
            items: vec![ConfigurationItem {
                scope_uri: None,
                section: Some("noctivue".to_string()),
            }],
        };
        match serde_json::to_value(params) {
            Ok(params) => {
                self.send_server_request(
                    "workspace/configuration",
                    params,
                    PendingRequest::Configuration,
                );
            }
            Err(error) => eprintln!("noctivue-analyzer: configuration request not sent: {error}"),
        }
    }

    /// Register the watched-file globs. Only sent when the client declared
    /// `workspace.didChangeWatchedFiles.dynamicRegistration`; otherwise the
    /// extension's static watchers (if any) keep sending the notifications.
    fn register_watched_files(&mut self) {
        let options = DidChangeWatchedFilesRegistrationOptions {
            watchers: WATCHED_FILE_GLOBS
                .iter()
                .map(|pattern| FileSystemWatcher {
                    glob_pattern: GlobPattern::String((*pattern).to_string()),
                    kind: None,
                })
                .collect(),
        };
        let options = match serde_json::to_value(options) {
            Ok(options) => options,
            Err(error) => {
                eprintln!("noctivue-analyzer: watched-file registration not sent: {error}");
                return;
            }
        };
        let params = RegistrationParams {
            registrations: vec![Registration {
                id: "noctivue-watched-files".to_string(),
                method: "workspace/didChangeWatchedFiles".to_string(),
                register_options: Some(options),
            }],
        };
        match serde_json::to_value(params) {
            Ok(params) => {
                self.send_server_request(
                    "client/registerCapability",
                    params,
                    PendingRequest::WatchedFilesRegistration,
                );
            }
            Err(error) => {
                eprintln!("noctivue-analyzer: watched-file registration not sent: {error}")
            }
        }
    }

    /// Route a client response to the server-initiated request that sent it.
    ///
    /// Unknown ids are ignored (a response may arrive for a request this
    /// server no longer tracks). Errors never abort the server: they are
    /// logged and the previous settings/registration state is kept.
    fn handle_response(&mut self, response: Response) {
        let Some(position) = self
            .pending_requests
            .iter()
            .position(|(id, _)| *id == response.id)
        else {
            return;
        };
        let (_, pending) = self.pending_requests.remove(position);
        match (pending, response.response_kind) {
            (PendingRequest::Configuration, ResponseKind::Ok { result }) => {
                // Exactly one section was asked for: the answer is a
                // one-element array. Anything else keeps the old settings.
                let section = result
                    .as_array()
                    .and_then(|values| values.first())
                    .cloned()
                    .unwrap_or(serde_json::Value::Null);
                self.apply_settings(&section);
            }
            (PendingRequest::Configuration, ResponseKind::Err { error }) => {
                log_message(
                    &self.connection.sender,
                    2,
                    format!(
                        "workspace/configuration failed: {} (keeping current settings)",
                        error.message
                    ),
                );
            }
            (PendingRequest::WatchedFilesRegistration, ResponseKind::Ok { .. }) => {}
            (PendingRequest::WatchedFilesRegistration, ResponseKind::Err { error }) => {
                log_message(
                    &self.connection.sender,
                    2,
                    format!(
                        "watched-file registration failed: {} (the client may still send changes)",
                        error.message
                    ),
                );
            }
        }
    }

    /// Apply a settings object and acknowledge it in the Output panel.
    fn apply_settings(&mut self, settings: &serde_json::Value) {
        self.workspace.apply_settings(settings);
        log_message(
            &self.connection.sender,
            3,
            format!(
                "noctivue settings applied: {}",
                self.workspace.settings_summary()
            ),
        );
    }

    /// Settings changed on the client. Clients that support
    /// `workspace/configuration` are asked again (the notification payload is
    /// only a hint); for everyone else the payload itself is applied, with
    /// the `noctivue` section unwrapped when present.
    fn handle_did_change_configuration(&mut self, notif: Notification) {
        let params: DidChangeConfigurationParams = match serde_json::from_value(notif.params) {
            Ok(params) => params,
            Err(error) => {
                eprintln!("Failed to parse didChangeConfiguration params: {error}");
                return;
            }
        };
        if self.client_supports_configuration() {
            self.request_configuration();
            return;
        }
        if params.settings.is_null() {
            return;
        }
        let section = params
            .settings
            .get("noctivue")
            .cloned()
            .unwrap_or(params.settings);
        self.apply_settings(&section);
    }

    fn handle_request(&mut self, req: Request) -> Result<()> {
        // LSP spec: after `shutdown` every further request (including a
        // second shutdown) is answered with InvalidRequest.
        if self.shutdown_requested {
            self.send_error_code(
                req.id,
                ErrorCode::InvalidRequest,
                format!("request {} received after shutdown", req.method),
            );
            return Ok(());
        }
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
            "textDocument/diagnostic" => self.handle_document_diagnostic(req),
            "workspace/diagnostic" => self.handle_workspace_diagnostic(req),
            _ => self.send_error_code(
                req.id,
                ErrorCode::MethodNotFound,
                format!("Method not found: {}", req.method),
            ),
        }
        Ok(())
    }

    fn handle_notification(&mut self, notif: Notification) -> Result<()> {
        if notif.method == "exit" {
            // LSP spec: success only when shutdown was requested first.
            std::process::exit(if self.shutdown_requested {
                EXIT_AFTER_SHUTDOWN
            } else {
                EXIT_WITHOUT_SHUTDOWN
            });
        }
        if self.shutdown_requested {
            return Ok(());
        }
        match notif.method.as_str() {
            "textDocument/didOpen" => self.handle_did_open(notif),
            "textDocument/didChange" => self.handle_did_change(notif),
            "textDocument/didClose" => self.handle_did_close(notif),
            "textDocument/didSave" => self.handle_did_save(notif),
            "workspace/didChangeConfiguration" => self.handle_did_change_configuration(notif),
            "workspace/didChangeWatchedFiles" => self.handle_did_change_watched_files(notif),
            "workspace/didChangeWorkspaceFolders" => {
                self.handle_did_change_workspace_folders(notif)
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_shutdown(&mut self, req: Request) {
        self.shutdown_requested = true;
        self.send_ok(req.id, serde_json::Value::Null);
    }

    // ── Response helpers (no unwrap in request paths) ──────────────────────

    pub(crate) fn send_ok(&self, id: RequestId, value: serde_json::Value) {
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_ok(id, value)));
    }

    /// Serialize a handler result. A serialization failure is answered as a
    /// proper error response instead of panicking the server.
    pub(crate) fn send_value<T: serde::Serialize>(&self, id: RequestId, value: T) {
        match serde_json::to_value(value) {
            Ok(value) => self.send_ok(id, value),
            Err(error) => self.send_error(id, format!("failed to encode response: {error}")),
        }
    }

    pub(crate) fn send_error(&self, id: RequestId, message: String) {
        self.send_error_code(id, ErrorCode::InternalError, message);
    }

    pub(crate) fn send_error_code(&self, id: RequestId, code: ErrorCode, message: String) {
        let _ = self
            .connection
            .sender
            .send(Message::Response(Response::new_err(
                id,
                code as i32,
                message,
            )));
    }

    /// `$/progress` notification for a client-provided token (partial
    /// results, work-done progress). A serialization failure is dropped: the
    /// final response still carries the request's real result.
    pub(crate) fn send_progress<T: serde::Serialize>(&self, token: ProgressToken, value: T) {
        let Ok(value) = serde_json::to_value(value) else {
            return;
        };
        let params = serde_json::json!({ "token": token, "value": value });
        let _ = self
            .connection
            .sender
            .send(Message::Notification(Notification::new(
                "$/progress".to_string(),
                params,
            )));
    }

    // ── Shared analysis / document helpers ─────────────────────────────────

    pub(crate) fn text_at(&self, uri: &Uri) -> Option<&str> {
        self.documents.text(uri)
    }

    /// Shared pipeline result for hover/definition/completion: the analysis
    /// cached at the last open/change, recomputed on demand only when the
    /// document was never analyzed (e.g. a request racing didOpen).
    pub(crate) fn cached_analysis(&mut self, uri: &Uri) -> Option<AnalysisResult> {
        if let Some(analysis) = self.documents.analysis(uri) {
            return Some(analysis.clone());
        }
        let text = self.documents.text(uri)?.to_string();
        if nestpkg::is_nestpkg_uri(uri) || is_artifact_uri(uri) {
            return None;
        }
        let analysis = analyze_file_with_roots(
            workspace::analysis_path(uri),
            &text,
            &workspace::package_roots_for(uri),
        );
        self.documents.set_analysis(uri, Some(analysis.clone()));
        Some(analysis)
    }

    /// Run the shared analysis pipeline for one document without publishing:
    /// refreshes the cached analysis and returns the LSP diagnostics. Push
    /// (`analyze_and_publish`) and pull (`textDocument/diagnostic`,
    /// `workspace/diagnostic`) both go through here, so they can never
    /// disagree about what the compiler said.
    pub(crate) fn document_diagnostics(&mut self, uri: &Uri, text: &str) -> Vec<Diagnostic> {
        if nestpkg::is_nestpkg_uri(uri) {
            return nestpkg::diagnostics_for_uri(uri, text);
        }
        if is_artifact_uri(uri) {
            // Build artifacts ride the `.nv` language (hover, completion,
            // symbols all work on dumps) but never get diagnostics: they are
            // generated, so error squiggles would be noise
            // (STYLE_GUIDE.md §6.7).
            return Vec::new();
        }
        let result = analyze_file_with_roots(
            workspace::analysis_path(uri),
            text,
            &workspace::package_roots_for(uri),
        );
        let diagnostics = result
            .diagnostics
            .iter()
            .map(|d| diagnostic_to_lsp(&result.source, uri, d))
            .collect();
        self.documents.set_analysis(uri, Some(result));
        diagnostics
    }

    /// Re-run the pipeline for `text` and publish its diagnostics. The result
    /// also refreshes the per-document analysis cache.
    pub(crate) fn analyze_and_publish(&mut self, uri: &Uri, version: i32, text: &str) {
        let diagnostics = self.document_diagnostics(uri, text);
        self.publish_diagnostics(uri, Some(version), diagnostics);
    }

    pub(crate) fn publish_diagnostics(
        &self,
        uri: &Uri,
        version: Option<i32>,
        diagnostics: Vec<Diagnostic>,
    ) {
        // A pull-capable client owns the diagnostic lifecycle (LSP guidance:
        // do not mix push and pull for the same documents). Analysis still
        // runs above, so the cached result stays warm for pull requests.
        if self.pull_diagnostics {
            return;
        }
        let params = PublishDiagnosticsParams {
            uri: uri.clone(),
            diagnostics,
            version,
        };
        match serde_json::to_value(params) {
            Ok(value) => {
                let _ = self
                    .connection
                    .sender
                    .send(Message::Notification(Notification::new(
                        "textDocument/publishDiagnostics".to_string(),
                        value,
                    )));
            }
            Err(error) => eprintln!("noctivue-analyzer: diagnostics not published: {error}"),
        }
    }

    /// Target file URI + text: open-document state wins, else disk.
    pub(crate) fn target_source(&self, path: &Path) -> Option<(Uri, String)> {
        let uri: Uri = fs_path_to_uri(path).parse().ok()?;
        if let Some(doc) = self.documents.get(&uri) {
            return Some((uri, doc.text().to_string()));
        }
        let text = std::fs::read_to_string(path).ok()?;
        Some((uri, text))
    }
}

/// Exit codes for the `exit` notification (LSP spec: 0 only after shutdown).
pub(crate) const EXIT_AFTER_SHUTDOWN: i32 = 0;
pub(crate) const EXIT_WITHOUT_SHUTDOWN: i32 = 1;

/// Fire-and-forget `window/logMessage` notification.
pub(crate) fn log_message(sender: &crossbeam_channel::Sender<Message>, typ: i64, message: String) {
    let _ = sender.send(Message::Notification(Notification::new(
        "window/logMessage".to_string(),
        serde_json::json!({ "type": typ, "message": message }),
    )));
}

fn server_capabilities() -> ServerCapabilities {
    ServerCapabilities {
        // UTF-16 is the protocol default; advertising it makes the choice
        // explicit and is what every range in this server is computed in
        // (see `text::LineIndex`).
        position_encoding: Some(PositionEncodingKind::UTF16),
        // Incremental sync: `contentChanges` may carry UTF-16 ranges (see
        // `documents::apply_content_changes`); a change without a range is
        // still a full-document replace, so FULL-sync clients keep working.
        text_document_sync: Some(TextDocumentSyncCapability::Options(
            TextDocumentSyncOptions {
                open_close: Some(true),
                change: Some(TextDocumentSyncKind::INCREMENTAL),
                will_save: None,
                will_save_wait_until: None,
                save: Some(TextDocumentSyncSaveOptions::SaveOptions(SaveOptions {
                    include_text: Some(false),
                })),
            },
        )),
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
        semantic_tokens_provider: Some(SemanticTokensServerCapabilities::SemanticTokensOptions(
            SemanticTokensOptions {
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
            },
        )),
        signature_help_provider: Some(SignatureHelpOptions {
            trigger_characters: Some(vec!["(".into(), ",".into()]),
            retrigger_characters: Some(vec![",".into()]),
            work_done_progress_options: Default::default(),
        }),
        code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
        // Workspace folders are captured from `initialize` and kept in sync
        // through `workspace/didChangeWorkspaceFolders`.
        workspace: Some(WorkspaceServerCapabilities {
            workspace_folders: Some(WorkspaceFoldersServerCapabilities {
                supported: Some(true),
                change_notifications: Some(OneOf::Left(true)),
            }),
            file_operations: None,
        }),
        ..Default::default()
    }
}

/// Build artifacts (`.nvc`) and IR dumps (`.nvir`) share the `.nv` language
/// outright - same grammar, same analysis path - with exactly one tweak: no
/// diagnostics (see [`ServerState::analyze_and_publish`]). Query parameters
/// are ignored the same way, so `?v=2`-style URIs route identically.
pub(crate) fn is_artifact_uri(uri: &Uri) -> bool {
    let s = uri.as_str();
    let path = s.split('?').next().unwrap_or(s);
    path.ends_with(".nvir") || path.ends_with(".nvc")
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
mod configuration_tests {
    use super::*;

    #[test]
    fn inline_configuration_is_applied_without_workspace_configuration_support() {
        let (connection, client) = Connection::memory();
        let mut server = ServerState::new(connection);
        server.handle_did_change_configuration(Notification::new(
            "workspace/didChangeConfiguration".to_string(),
            serde_json::json!({
                "settings": {
                    "noctivue": { "workspaceDiagnostics": false, "workspaceMaxFiles": 9 }
                }
            }),
        ));
        assert!(!server.workspace.workspace_diagnostics_enabled());
        assert_eq!(server.workspace.settings().workspace_max_files, Some(9));
        // The acknowledgement is a log message: didChangeConfiguration is a
        // notification, so there is nothing to respond to.
        match client.receiver.try_recv() {
            Ok(Message::Notification(notification)) => {
                assert_eq!(notification.method, "window/logMessage");
            }
            other => panic!("expected a log notification, got {other:?}"),
        }
    }

    #[test]
    fn null_configuration_payload_keeps_current_settings() {
        let (connection, _client) = Connection::memory();
        let mut server = ServerState::new(connection);
        server.workspace.apply_settings(&serde_json::json!({
            "workspaceMaxFiles": 12
        }));
        server.handle_did_change_configuration(Notification::new(
            "workspace/didChangeConfiguration".to_string(),
            serde_json::json!({ "settings": null }),
        ));
        assert_eq!(server.workspace.settings().workspace_max_files, Some(12));
    }
}
