//! Request workers: everything that may run off the message loop.
//!
//! [`Shared`] is the state the loop and the workers both touch: the open
//! documents (text, version, analysis generation, cached analysis) and the
//! workspace (folders, settings, index slot). Each is one mutex; see the
//! concurrency model in [`crate::server`] for the lock order.
//!
//! [`RequestContext`] is what one worker gets: a clone of the connection
//! sender, the shared state, its own cancellation flag and a one-shot
//! response guard. A request is dispatched by [`crate::server`] as
//!
//! 1. insert `id -> flag` into the cancellation registry,
//! 2. spawn a thread running [`RequestContext::run`],
//! 3. `$/cancelRequest` (on the loop) flips the flag,
//! 4. the worker checks the flag before starting, before expensive stages
//!    and at response time: a cancelled request answers
//!    `RequestCanceled` (-32800) instead of its result,
//! 5. the registry entry is removed when the response is sent.
//!
//! Exactly one response per request is enforced by the guard: the first
//! send wins, later sends are ignored, and a handler that somehow produces
//! nothing is answered with `InternalError` by [`RequestContext::run`].

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use compiler::analysis::{analyze_file_with_roots, AnalysisResult};
use lsp_server::{
    ErrorCode, Message, Notification, Request, RequestId, Response, ResponseError, ResponseKind,
};
use lsp_types::*;

use crate::convert::{diagnostic_to_lsp, fs_path_to_uri};
use crate::documents::{DocumentSnapshot, Documents};
use crate::nestpkg;
use crate::server::is_artifact_uri;
use crate::workspace::{self, Workspace};

/// Lock a mutex, recovering the data if a worker panicked while holding it.
/// Poisoning must not wedge the server: the guarded values are plain maps and
/// flags, and a panic mid-update at worst loses one document entry.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The last encoded semantic-token array of one document: the base a
/// `textDocument/semanticTokens/full/delta` request diffs against.
pub(crate) struct CachedSemanticTokens {
    /// Names this exact array (document version + content hash), so a delta
    /// request only ever matches the result it was computed from.
    pub(crate) result_id: String,
    pub(crate) data: Vec<SemanticToken>,
}

/// State shared between the message loop and the worker threads.
pub(crate) struct Shared {
    pub(crate) documents: Mutex<Documents>,
    pub(crate) workspace: Mutex<Workspace>,
    /// Semantic-token delta base per document. A leaf lock like the others:
    /// short critical sections, never held across analysis.
    pub(crate) semantic_tokens: Mutex<HashMap<Uri, CachedSemanticTokens>>,
}

impl Shared {
    pub(crate) fn new() -> Self {
        Self {
            documents: Mutex::new(Documents::new()),
            workspace: Mutex::new(Workspace::new()),
            semantic_tokens: Mutex::new(HashMap::new()),
        }
    }

    // ── Semantic tokens ────────────────────────────────────────────────────

    /// The cached token array for `uri`, only when `result_id` names it.
    pub(crate) fn cached_semantic_tokens(
        &self,
        uri: &Uri,
        result_id: &str,
    ) -> Option<Vec<SemanticToken>> {
        let cache = lock(&self.semantic_tokens);
        let entry = cache.get(uri)?;
        (entry.result_id == result_id).then(|| entry.data.clone())
    }

    pub(crate) fn store_semantic_tokens(
        &self,
        uri: Uri,
        result_id: String,
        data: Vec<SemanticToken>,
    ) {
        lock(&self.semantic_tokens).insert(uri, CachedSemanticTokens { result_id, data });
    }

    pub(crate) fn clear_semantic_tokens(&self, uri: &Uri) {
        lock(&self.semantic_tokens).remove(uri);
    }

    // ── Documents ──────────────────────────────────────────────────────────

    pub(crate) fn snapshot(&self, uri: &Uri) -> Option<DocumentSnapshot> {
        lock(&self.documents).snapshot(uri)
    }

    pub(crate) fn snapshots(&self) -> Vec<DocumentSnapshot> {
        lock(&self.documents).snapshots()
    }

    pub(crate) fn text_at(&self, uri: &Uri) -> Option<String> {
        lock(&self.documents).text(uri).map(str::to_owned)
    }

    pub(crate) fn generation(&self, uri: &Uri) -> Option<u64> {
        lock(&self.documents).generation(uri)
    }

    /// Store an analysis only if `generation` is still current. `false`
    /// means the result is stale and must not be used any further.
    pub(crate) fn store_analysis(
        &self,
        uri: &Uri,
        generation: u64,
        analysis: Option<AnalysisResult>,
    ) -> bool {
        lock(&self.documents).set_analysis_if_current(uri, generation, analysis)
    }

    /// Shared pipeline result for hover/definition/…: the analysis cached
    /// at the snapshot generation, recomputed on demand only when the
    /// document was never analyzed (e.g. a request racing didOpen).
    ///
    /// The documents lock is held for the two short map operations only,
    /// never across the analysis.
    pub(crate) fn cached_analysis(&self, uri: &Uri) -> Option<AnalysisResult> {
        // One short lock: copy what the analysis needs, then release it.
        let snapshot = self.snapshot(uri)?;
        if let Some(analysis) = snapshot.analysis {
            return Some(analysis);
        }
        if nestpkg::is_nestpkg_uri(uri) || is_artifact_uri(uri) {
            return None;
        }
        let analysis = analyze_file_with_roots(
            workspace::analysis_path(uri),
            &snapshot.text,
            &workspace::package_roots_for(uri),
        );
        self.store_analysis(uri, snapshot.generation, Some(analysis.clone()));
        Some(analysis)
    }

    /// Run the shared analysis pipeline for one document without publishing:
    /// refreshes the cached analysis (only when `generation` is current) and
    /// returns the LSP diagnostics. Push and pull both go through here, so
    /// they can never disagree about what the compiler said.
    pub(crate) fn document_diagnostics(
        &self,
        uri: &Uri,
        text: &str,
        generation: u64,
    ) -> Vec<Diagnostic> {
        self.pipeline_diagnostics(uri, text, Some(generation))
    }

    /// Analyze a file that is not open (workspace diagnostics): the same
    /// pipeline as [`Self::document_diagnostics`], but nothing is cached -
    /// there is no open-document entry to store an analysis for.
    pub(crate) fn file_diagnostics(&self, uri: &Uri, text: &str) -> Vec<Diagnostic> {
        self.pipeline_diagnostics(uri, text, None)
    }

    /// One analysis for both entry points. Compiler diagnostics come first,
    /// then the linter's warnings in their deterministic (line, rule) order;
    /// `generation` is `Some` only for open documents.
    fn pipeline_diagnostics(
        &self,
        uri: &Uri,
        text: &str,
        generation: Option<u64>,
    ) -> Vec<Diagnostic> {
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
        let mut diagnostics: Vec<Diagnostic> = result
            .diagnostics
            .iter()
            .map(|d| diagnostic_to_lsp(&result.source, uri, d))
            .collect();
        diagnostics.extend(crate::lint::lint_diagnostics(uri, text));
        if let Some(generation) = generation {
            self.store_analysis(uri, generation, Some(result));
        }
        diagnostics
    }

    /// Target file URI + text: open-document state wins, else disk. The
    /// documents lock covers the map lookup only, not the disk read.
    pub(crate) fn target_source(&self, path: &Path) -> Option<(Uri, String)> {
        let uri: Uri = fs_path_to_uri(path).parse().ok()?;
        let open = {
            let documents = lock(&self.documents);
            documents.text(&uri).map(str::to_owned)
        };
        if let Some(text) = open {
            return Some((uri, text));
        }
        let text = std::fs::read_to_string(path).ok()?;
        Some((uri, text))
    }

    // ── Workspace ──────────────────────────────────────────────────────────

    /// Symbols for `query` from the index (`None` while a build runs).
    pub(crate) fn index_symbols(&self, query: &str) -> Option<Vec<noct_index::Symbol>> {
        lock(&self.workspace).index_symbols(query)
    }

    /// Candidate definitions for `name` visible from `from` through the
    /// index's import closure (`None` when the index is not ready).
    pub(crate) fn index_definitions(
        &self,
        name: &str,
        from: &Path,
    ) -> Option<Vec<noct_index::Symbol>> {
        lock(&self.workspace).index_definitions(name, from)
    }

    /// Members reachable through `type_name` from the index (`None` while a
    /// build runs).
    pub(crate) fn index_members_for_type(
        &self,
        type_name: &str,
    ) -> Option<Vec<noct_index::Symbol>> {
        lock(&self.workspace).index_members_for_type(type_name)
    }

    /// Indexed files as `(path, package root)` (`None` while a build runs).
    pub(crate) fn index_file_paths(
        &self,
    ) -> Option<Vec<(std::path::PathBuf, Option<std::path::PathBuf>)>> {
        lock(&self.workspace).index_file_paths()
    }

    /// Reference/rename file scope for `name` from `from` (`None` while a
    /// build runs).
    pub(crate) fn index_reference_scope(
        &self,
        name: &str,
        from: &Path,
    ) -> Option<workspace::ReferenceScope> {
        lock(&self.workspace).index_reference_scope(name, from)
    }

    pub(crate) fn workspace_diagnostics_enabled(&self) -> bool {
        lock(&self.workspace).workspace_diagnostics_enabled()
    }

    /// Cap on files per index build and per workspace diagnostic sweep.
    pub(crate) fn workspace_max_files(&self) -> usize {
        lock(&self.workspace).workspace_max_files()
    }
}

/// One dispatched request running on its worker thread.
pub(crate) struct RequestContext {
    pub(crate) sender: crossbeam_channel::Sender<Message>,
    pub(crate) shared: Arc<Shared>,
    pub(crate) cancellations: Arc<Mutex<HashMap<RequestId, Arc<AtomicBool>>>>,
    cancel: Arc<AtomicBool>,
    /// Shared with the spawner so a panicking handler can be answered too.
    responded: Arc<AtomicBool>,
}

impl RequestContext {
    pub(crate) fn new(
        sender: crossbeam_channel::Sender<Message>,
        shared: Arc<Shared>,
        cancellations: Arc<Mutex<HashMap<RequestId, Arc<AtomicBool>>>>,
        cancel: Arc<AtomicBool>,
        responded: Arc<AtomicBool>,
    ) -> Self {
        Self {
            sender,
            shared,
            cancellations,
            cancel,
            responded,
        }
    }

    /// The methods dispatched to workers. Everything else (lifecycle,
    /// unknown methods) is answered on the message loop.
    pub(crate) fn is_worker_request(method: &str) -> bool {
        matches!(
            method,
            "textDocument/hover"
                | "textDocument/definition"
                | "textDocument/typeDefinition"
                | "textDocument/implementation"
                | "textDocument/completion"
                | "textDocument/references"
                | "textDocument/rename"
                | "textDocument/prepareRename"
                | "textDocument/documentSymbol"
                | "textDocument/documentHighlight"
                | "textDocument/foldingRange"
                | "textDocument/selectionRange"
                | "workspace/symbol"
                | "textDocument/formatting"
                | "textDocument/rangeFormatting"
                | "textDocument/onTypeFormatting"
                | "textDocument/semanticTokens/full"
                | "textDocument/semanticTokens/full/delta"
                | "textDocument/semanticTokens/range"
                | "textDocument/signatureHelp"
                | "textDocument/codeAction"
                | "textDocument/diagnostic"
                | "workspace/diagnostic"
        )
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Dispatch one request on this worker and guarantee exactly one
    /// response: handlers answer themselves, and a handler that produced
    /// nothing is answered with `InternalError` here.
    pub(crate) fn run(mut self, req: Request) {
        let id = req.id.clone();
        // Cancelled before dispatch: answer immediately, run nothing.
        if self.is_cancelled() {
            self.send_error_code(
                id,
                ErrorCode::RequestCanceled,
                "request cancelled".to_string(),
            );
            return;
        }
        match req.method.as_str() {
            "textDocument/hover" => self.handle_hover(req),
            "textDocument/definition" => self.handle_definition(req),
            "textDocument/typeDefinition" => self.handle_type_definition(req),
            "textDocument/implementation" => self.handle_implementation(req),
            "textDocument/completion" => self.handle_completion(req),
            "textDocument/references" => self.handle_references(req),
            "textDocument/rename" => self.handle_rename(req),
            "textDocument/prepareRename" => self.handle_prepare_rename(req),
            "textDocument/documentSymbol" => self.handle_document_symbols(req),
            "textDocument/documentHighlight" => self.handle_document_highlight(req),
            "textDocument/foldingRange" => self.handle_folding_ranges(req),
            "textDocument/selectionRange" => self.handle_selection_ranges(req),
            "workspace/symbol" => self.handle_workspace_symbols(req),
            "textDocument/formatting" => self.handle_formatting(req),
            "textDocument/rangeFormatting" => self.handle_range_formatting(req),
            "textDocument/onTypeFormatting" => self.handle_on_type_formatting(req),
            "textDocument/semanticTokens/full" => self.handle_semantic_tokens(req),
            "textDocument/semanticTokens/full/delta" => self.handle_semantic_tokens_delta(req),
            "textDocument/semanticTokens/range" => self.handle_semantic_tokens_range(req),
            "textDocument/signatureHelp" => self.handle_signature_help(req),
            "textDocument/codeAction" => self.handle_code_action(req),
            "textDocument/diagnostic" => self.handle_document_diagnostic(req),
            "workspace/diagnostic" => self.handle_workspace_diagnostic(req),
            other => self.send_error_code(
                req.id,
                ErrorCode::MethodNotFound,
                format!("Method not found: {other}"),
            ),
        }
        if !self.responded.load(Ordering::SeqCst) {
            self.send_error_code(
                id,
                ErrorCode::InternalError,
                "request handler produced no response".to_string(),
            );
        }
    }

    // ── Responses ─────────────────────────────────────────────────────────

    /// Send the one response of this request. Later calls are ignored. A
    /// request cancelled by the time the response is ready answers
    /// `RequestCanceled` instead of its result (the LSP spec allows either
    /// when the result raced to completion; the client only ever gets one).
    fn emit(&mut self, id: RequestId, kind: ResponseKind) {
        if self.responded.swap(true, Ordering::SeqCst) {
            return;
        }
        let response = if self.is_cancelled() {
            Response::new_err(
                id.clone(),
                ErrorCode::RequestCanceled as i32,
                "request cancelled".to_string(),
            )
        } else {
            match kind {
                ResponseKind::Ok { result } => Response::new_ok(id.clone(), result),
                ResponseKind::Err { error } => {
                    Response::new_err(id.clone(), error.code, error.message)
                }
            }
        };
        let _ = self.sender.send(Message::Response(response));
        lock(&self.cancellations).remove(&id);
    }

    pub(crate) fn send_ok(&mut self, id: RequestId, value: serde_json::Value) {
        self.emit(id, ResponseKind::Ok { result: value });
    }

    /// Serialize a handler result. A serialization failure is answered as a
    /// proper error response instead of panicking the server.
    pub(crate) fn send_value<T: serde::Serialize>(&mut self, id: RequestId, value: T) {
        match serde_json::to_value(value) {
            Ok(value) => self.send_ok(id, value),
            Err(error) => self.send_error(id, format!("failed to encode response: {error}")),
        }
    }

    pub(crate) fn send_error(&mut self, id: RequestId, message: String) {
        self.send_error_code(id, ErrorCode::InternalError, message);
    }

    pub(crate) fn send_error_code(&mut self, id: RequestId, code: ErrorCode, message: String) {
        self.emit(
            id,
            ResponseKind::Err {
                error: ResponseError {
                    code: code as i32,
                    message,
                    data: None,
                },
            },
        );
    }

    /// `$/progress` notification for a client-provided token (partial
    /// results, work-done progress). Not a response: it never consumes the
    /// one-shot guard, and a serialization failure is dropped because the
    /// final response still carries the request's real result.
    pub(crate) fn send_progress<T: serde::Serialize>(&self, token: ProgressToken, value: T) {
        let Ok(value) = serde_json::to_value(value) else {
            return;
        };
        let params = serde_json::json!({ "token": token, "value": value });
        let _ = self.sender.send(Message::Notification(Notification::new(
            "$/progress".to_string(),
            params,
        )));
    }

    // ── State access (delegates to the shared state) ─────────────────────

    pub(crate) fn text_at(&self, uri: &Uri) -> Option<String> {
        self.shared.text_at(uri)
    }

    pub(crate) fn document_snapshot(&self, uri: &Uri) -> Option<DocumentSnapshot> {
        self.shared.snapshot(uri)
    }

    pub(crate) fn open_snapshots(&self) -> Vec<DocumentSnapshot> {
        self.shared.snapshots()
    }

    /// Cancellation check points are the entry of [`Self::run`], the start of
    /// [`Self::cached_analysis`]/[`Self::document_diagnostics`] and the
    /// response send. The compiler call itself is not interruptible, so a
    /// cancel that lands mid-analysis takes effect when it returns.
    pub(crate) fn cached_analysis(&self, uri: &Uri) -> Option<AnalysisResult> {
        if self.is_cancelled() {
            return None;
        }
        self.shared.cached_analysis(uri)
    }

    pub(crate) fn document_diagnostics(
        &self,
        uri: &Uri,
        text: &str,
        generation: u64,
    ) -> Vec<Diagnostic> {
        if self.is_cancelled() {
            return Vec::new();
        }
        self.shared.document_diagnostics(uri, text, generation)
    }

    /// Diagnostics for a file that is not open (workspace sweep). The
    /// cancellation check is per file: the caller loops over many.
    pub(crate) fn file_diagnostics(&self, uri: &Uri, text: &str) -> Vec<Diagnostic> {
        if self.is_cancelled() {
            return Vec::new();
        }
        self.shared.file_diagnostics(uri, text)
    }

    pub(crate) fn target_source(&self, path: &Path) -> Option<(Uri, String)> {
        self.shared.target_source(path)
    }

    pub(crate) fn index_symbols(&self, query: &str) -> Option<Vec<noct_index::Symbol>> {
        self.shared.index_symbols(query)
    }

    pub(crate) fn index_definitions(
        &self,
        name: &str,
        from: &Path,
    ) -> Option<Vec<noct_index::Symbol>> {
        self.shared.index_definitions(name, from)
    }

    pub(crate) fn index_members_for_type(
        &self,
        type_name: &str,
    ) -> Option<Vec<noct_index::Symbol>> {
        self.shared.index_members_for_type(type_name)
    }

    pub(crate) fn index_file_paths(
        &self,
    ) -> Option<Vec<(std::path::PathBuf, Option<std::path::PathBuf>)>> {
        self.shared.index_file_paths()
    }

    pub(crate) fn index_reference_scope(
        &self,
        name: &str,
        from: &Path,
    ) -> Option<workspace::ReferenceScope> {
        self.shared.index_reference_scope(name, from)
    }

    pub(crate) fn workspace_diagnostics_enabled(&self) -> bool {
        self.shared.workspace_diagnostics_enabled()
    }

    pub(crate) fn workspace_max_files(&self) -> usize {
        self.shared.workspace_max_files()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_server::Connection;

    fn hover_request(id: i32) -> Request {
        Request::new(
            RequestId::from(id),
            "textDocument/hover".to_string(),
            serde_json::json!({
                "textDocument": { "uri": "file:///t.nv" },
                "position": { "line": 0, "character": 0 }
            }),
        )
    }

    fn context(
        cancel: bool,
    ) -> (
        RequestContext,
        Connection,
        Arc<Mutex<HashMap<RequestId, Arc<AtomicBool>>>>,
    ) {
        let (server, client) = Connection::memory();
        let cancellations = Arc::new(Mutex::new(HashMap::new()));
        let flag = Arc::new(AtomicBool::new(cancel));
        cancellations
            .lock()
            .unwrap()
            .insert(RequestId::from(1), Arc::clone(&flag));
        let context = RequestContext::new(
            server.sender.clone(),
            Arc::new(Shared::new()),
            Arc::clone(&cancellations),
            flag,
            Arc::new(AtomicBool::new(false)),
        );
        (context, client, cancellations)
    }

    fn expect_response(client: &Connection) -> lsp_server::Response {
        match client.receiver.try_recv() {
            Ok(Message::Response(response)) => response,
            other => panic!("expected one response, got {other:?}"),
        }
    }

    fn expect_no_more(client: &Connection) {
        assert!(
            client.receiver.try_recv().is_err(),
            "a request must answer exactly once"
        );
    }

    #[test]
    fn cancelled_request_answers_request_canceled_once_and_clears_the_registry() {
        let (context, client, cancellations) = context(true);
        context.run(hover_request(1));
        let response = expect_response(&client);
        assert_eq!(response.id, RequestId::from(1));
        match response.response_kind {
            ResponseKind::Err { error } => assert_eq!(error.code, -32800),
            ResponseKind::Ok { result } => panic!("cancelled request answered {result}"),
        }
        expect_no_more(&client);
        assert!(cancellations.lock().unwrap().is_empty());
    }

    #[test]
    fn uncancelled_request_answers_its_result_once() {
        let (context, client, cancellations) = context(false);
        context.run(hover_request(1));
        let response = expect_response(&client);
        assert_eq!(response.id, RequestId::from(1));
        match response.response_kind {
            ResponseKind::Ok { result } => assert_eq!(result, serde_json::Value::Null),
            ResponseKind::Err { error } => panic!("unexpected error {}", error.message),
        }
        expect_no_more(&client);
        assert!(cancellations.lock().unwrap().is_empty());
    }

    #[test]
    fn only_dispatchable_methods_are_routed_to_workers() {
        assert!(RequestContext::is_worker_request("textDocument/hover"));
        assert!(RequestContext::is_worker_request("workspace/diagnostic"));
        assert!(!RequestContext::is_worker_request("shutdown"));
        assert!(!RequestContext::is_worker_request("$/cancelRequest"));
        assert!(!RequestContext::is_worker_request("textDocument/didOpen"));
    }
}
