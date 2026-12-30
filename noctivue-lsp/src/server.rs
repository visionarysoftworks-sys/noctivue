//! Server shell: [`ServerState`], capabilities, request/notification
//! dispatch and the `shutdown`/`exit` lifecycle.
//!
//! Boundary: this module owns the connection, the dispatch tables and the
//! push-diagnostics scheduling. It implements no language feature itself -
//! `handlers/*` does. Document state lives in [`crate::documents`],
//! workspace-scoped state in [`crate::workspace`]; both are reached through
//! the shared state defined in [`crate::worker`].
//!
//! # Concurrency model
//!
//! The message loop never runs analysis. Analysis-bearing requests (hover,
//! definition, completion, symbols, diagnostics, … - the list is
//! [`RequestContext::is_worker_request`]) are dispatched to one worker thread
//! each; push diagnostics for `didOpen`/`didChange`/`didSave`/watched files
//! run on their own short-lived threads too. Workers get everything they
//! need at dispatch time: the shared document/workspace state behind
//! `Arc<Mutex<…>>`, a clone of the connection sender, and their own
//! cancellation flag. Notifications stay on the loop and mutate shared state
//! in channel order, so a request dispatched after a `didChange` already
//! sees the new text.
//!
//! # Locks
//!
//! Long-lived locks: [`Shared::documents`] and [`Shared::workspace`]. Rules:
//! - The two are never held at the same time; take what you need, copy it
//!   out, release, then take the other.
//! - The workspace index slot (inside [`Workspace`]) is only ever taken with
//!   `try_lock` by the loop and workers, so a finishing background index
//!   build can never block them.
//! - The cancellation registry is a leaf lock: taken only by the loop and by
//!   the final response send, never while holding another lock.
//! - No lock is held across a full analysis: workers copy text out of the
//!   document under the documents lock, analyze outside it, and re-take the
//!   lock only to store the result if its analysis generation is still
//!   current.
//!
//! Every request answers exactly once: the worker's response guard ignores
//! later sends, substitutes `RequestCanceled` when the request was cancelled
//! by response time, and the loop answers anything that produced nothing.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use lsp_server::{
    Connection, ErrorCode, Message, Notification, Request, RequestId, Response, ResponseKind,
};
use lsp_types::*;

use crate::worker::{lock, RequestContext, Shared};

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

/// Debounce for push analysis after `didChange`: a newer change bumps the
/// document generation, so the waiting worker exits instead of analyzing
/// text that is already superseded. Open/save are not debounced.
const PUSH_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(150);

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
    /// Document + workspace state shared with the request workers.
    pub(crate) shared: Arc<Shared>,
    pub(crate) capabilities: ServerCapabilities,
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
    /// In-flight request ids → their cancellation flag. `$/cancelRequest`
    /// flips the flag; the worker removes the entry when it responds.
    cancellations: Arc<Mutex<HashMap<RequestId, Arc<AtomicBool>>>>,
}

impl ServerState {
    pub(crate) fn new(connection: Connection) -> Self {
        Self {
            connection,
            shared: Arc::new(Shared::new()),
            capabilities: server_capabilities(),
            client_capabilities: ClientCapabilities::default(),
            pending_requests: Vec::new(),
            next_server_request_id: 0,
            pull_diagnostics: false,
            shutdown_requested: false,
            cancellations: Arc::new(Mutex::new(HashMap::new())),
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
        lock(&self.shared.workspace).start_index_build(&self.connection.sender);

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
        lock(&self.shared.workspace).configure(workspace_folders, root_uri, initialization_options);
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
        let summary = {
            let mut workspace = lock(&self.shared.workspace);
            workspace.apply_settings(settings);
            workspace.settings_summary()
        };
        log_message(
            &self.connection.sender,
            3,
            format!("noctivue settings applied: {summary}"),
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
            "shutdown" => self.handle_shutdown(req),
            method if RequestContext::is_worker_request(method) => self.spawn_request(req),
            _ => self.send_error_code(
                req.id,
                ErrorCode::MethodNotFound,
                format!("Method not found: {}", req.method),
            ),
        }
        Ok(())
    }

    /// Dispatch one request to a worker thread. The loop never runs
    /// analysis; it only registers the id for cancellation and hands the
    /// worker the shared state.
    fn spawn_request(&mut self, req: Request) {
        let id = req.id.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut registry = lock(&self.cancellations);
            registry.insert(id.clone(), Arc::clone(&cancel));
        }
        let responded = Arc::new(AtomicBool::new(false));
        let context = RequestContext::new(
            self.connection.sender.clone(),
            Arc::clone(&self.shared),
            Arc::clone(&self.cancellations),
            Arc::clone(&cancel),
            Arc::clone(&responded),
        );
        // The fallback answers a request whose handler panicked: without it
        // the client would wait forever for a response.
        let fallback_sender = self.connection.sender.clone();
        let fallback_registry = Arc::clone(&self.cancellations);
        let fallback_id = id;
        std::thread::spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                context.run(req);
            }));
            if outcome.is_err() && !responded.swap(true, Ordering::SeqCst) {
                let _ = fallback_sender.send(Message::Response(Response::new_err(
                    fallback_id.clone(),
                    ErrorCode::InternalError as i32,
                    "request handler panicked".to_string(),
                )));
                lock(&fallback_registry).remove(&fallback_id);
            }
        });
    }

    /// `$/cancelRequest`: flip the flag of a known in-flight request. An
    /// unknown id is ignored (the request may have raced to completion).
    fn handle_cancel_request(&mut self, notif: Notification) {
        let Ok(params) = serde_json::from_value::<CancelParams>(notif.params) else {
            return;
        };
        let id = match params.id {
            NumberOrString::Number(number) => RequestId::from(number),
            NumberOrString::String(string) => RequestId::from(string),
        };
        let flag = {
            let registry = lock(&self.cancellations);
            registry.get(&id).cloned()
        };
        if let Some(flag) = flag {
            flag.store(true, Ordering::SeqCst);
        }
    }

    /// Analyze `text` for `uri` in the background and publish the result
    /// only if its generation is still the document's current one.
    ///
    /// `debounce` is used for `didChange`: the worker waits briefly before
    /// spending CPU, and a newer change (which bumped the generation) makes
    /// it exit without analyzing at all. Open/save run immediately.
    pub(crate) fn spawn_push_analysis(
        &self,
        uri: Uri,
        version: i32,
        text: String,
        generation: u64,
        debounce: bool,
    ) {
        let shared = Arc::clone(&self.shared);
        let sender = self.connection.sender.clone();
        let pull_diagnostics = self.pull_diagnostics;
        std::thread::spawn(move || {
            if debounce {
                std::thread::sleep(PUSH_DEBOUNCE);
            }
            if shared.generation(&uri) != Some(generation) {
                return; // superseded while waiting
            }
            let diagnostics = shared.document_diagnostics(&uri, &text, generation);
            if pull_diagnostics {
                // Pull-capable clients own the diagnostic lifecycle; the
                // analysis above still keeps the cache warm for them.
                return;
            }
            let params = PublishDiagnosticsParams {
                uri: uri.clone(),
                diagnostics,
                version: Some(version),
            };
            let Ok(value) = serde_json::to_value(params) else {
                return;
            };
            // Check-and-send under the documents lock: a `didChange` that
            // would supersede this result cannot slip in between.
            let documents = lock(&shared.documents);
            if documents.generation(&uri) != Some(generation) {
                return;
            }
            let _ = sender.send(Message::Notification(Notification::new(
                "textDocument/publishDiagnostics".to_string(),
                value,
            )));
        });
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
            "$/cancelRequest" => self.handle_cancel_request(notif),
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
            trigger_characters: Some(vec![
                ".".to_string(),
                ":".to_string(),
                "(".to_string(),
                "@".to_string(),
                "/".to_string(),
            ]),
            ..Default::default()
        }),
        references_provider: Some(OneOf::Left(true)),
        // `prepareRename` validates the word under the cursor before the
        // client asks for the edit (see `handlers::editing`).
        rename_provider: Some(OneOf::Right(RenameOptions {
            prepare_provider: Some(true),
            work_done_progress_options: Default::default(),
        })),
        document_symbol_provider: Some(OneOf::Left(true)),
        workspace_symbol_provider: Some(OneOf::Left(true)),
        document_formatting_provider: Some(OneOf::Left(true)),
        document_range_formatting_provider: Some(OneOf::Left(true)),
        // On-type indent after a block opener and dedent on `}` (see
        // `handlers::editing` for the exact deterministic rules).
        document_on_type_formatting_provider: Some(DocumentOnTypeFormattingOptions {
            first_trigger_character: "\n".to_string(),
            more_trigger_character: Some(vec!["}".to_string()]),
        }),
        folding_range_provider: Some(FoldingRangeProviderCapability::Simple(true)),
        selection_range_provider: Some(SelectionRangeProviderCapability::Simple(true)),
        document_highlight_provider: Some(OneOf::Left(true)),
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
                        "method".into(),
                        "property".into(),
                        "modifier".into(),
                        "declaration".into(),
                    ],
                    token_modifiers: vec!["documentation".into()],
                },
                range: Some(true),
                // Delta edits over the cached full-document array.
                full: Some(SemanticTokensFullOptions::Delta { delta: Some(true) }),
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
        assert!(!lock(&server.shared.workspace).workspace_diagnostics_enabled());
        assert_eq!(
            lock(&server.shared.workspace)
                .settings()
                .workspace_max_files,
            Some(9)
        );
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
        lock(&server.shared.workspace).apply_settings(&serde_json::json!({
            "workspaceMaxFiles": 12
        }));
        server.handle_did_change_configuration(Notification::new(
            "workspace/didChangeConfiguration".to_string(),
            serde_json::json!({ "settings": null }),
        ));
        assert_eq!(
            lock(&server.shared.workspace)
                .settings()
                .workspace_max_files,
            Some(12)
        );
    }

    fn cancel(server: &mut ServerState, id: serde_json::Value) {
        server.handle_cancel_request(Notification::new(
            "$/cancelRequest".to_string(),
            serde_json::json!({ "id": id }),
        ));
    }

    #[test]
    fn cancel_flags_only_known_request_ids() {
        let (connection, _client) = Connection::memory();
        let mut server = ServerState::new(connection);

        // Unknown id: ignored, nothing is registered for it.
        cancel(&mut server, serde_json::json!(42));
        assert!(lock(&server.cancellations).is_empty());

        // Known id: its flag flips; other entries are untouched.
        let cancelled = Arc::new(AtomicBool::new(false));
        let untouched = Arc::new(AtomicBool::new(false));
        {
            let mut registry = lock(&server.cancellations);
            registry.insert(RequestId::from(7), Arc::clone(&cancelled));
            registry.insert(RequestId::from(8), Arc::clone(&untouched));
        }
        cancel(&mut server, serde_json::json!(7));
        assert!(cancelled.load(Ordering::SeqCst));
        assert!(!untouched.load(Ordering::SeqCst));

        // String ids are distinct from numeric ones.
        cancel(&mut server, serde_json::json!("7"));
        assert!(lock(&server.cancellations).contains_key(&RequestId::from(7)));

        // Malformed params are ignored, never fatal.
        server.handle_cancel_request(Notification::new(
            "$/cancelRequest".to_string(),
            serde_json::json!({ "id": null }),
        ));
    }
}
