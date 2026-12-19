//! Pull diagnostics: `textDocument/diagnostic` and `workspace/diagnostic`.
//!
//! Boundary: shapes the reports; the analysis itself is the shared pipeline
//! in `server.rs` ([`ServerState::document_diagnostics`]), so pull and push
//! can never disagree about what the compiler said.
//!
//! Semantics (LSP 3.17 pull model):
//! - `textDocument/diagnostic` returns a FULL report whose `resultId` is the
//!   open document's version as a string. `previousResultId` is accepted but
//!   never answered with `unchanged`: a pull re-runs the pipeline (per-version
//!   result caching is a later optimization), and claiming "unchanged" for
//!   a version we did not compare could hide new diagnostics.
//! - Only open documents are analyzed. A document the server does not track
//!   has no text or version, so it yields an empty full report - the same
//!   lifecycle as the push path's clear on close.
//! - The pipeline has no fallible step (compiler errors are diagnostics,
//!   nestpkg parse errors are diagnostics), so there is no error report:
//!   `items: []` always means "nothing to report", never "retry later". A
//!   request that cannot even be parsed is answered with an LSP error.
//! - `workspace/diagnostic` reports every open document (bounded, see
//!   [`ServerState::workspace_diagnostic_items`]). When the client sent a
//!   `partialResultToken`, the reports go out as one `$/progress` batch and
//!   the final response is empty, as the spec prescribes.

use lsp_server::Request;
use lsp_types::*;

use crate::worker::RequestContext;

impl RequestContext {
    pub(crate) fn handle_document_diagnostic(&mut self, req: Request) {
        let params: DocumentDiagnosticParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid diagnostic params: {error}"));
                return;
            }
        };
        let report = self.document_diagnostic_report(&params.text_document.uri);
        self.send_value(req.id, DocumentDiagnosticReportResult::Report(report));
    }

    pub(crate) fn handle_workspace_diagnostic(&mut self, req: Request) {
        let params: WorkspaceDiagnosticParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(
                    req.id,
                    format!("Invalid workspace diagnostic params: {error}"),
                );
                return;
            }
        };
        let items = self.workspace_diagnostic_items();
        match params.partial_result_params.partial_result_token {
            // Stream the one bounded batch, then an empty final report: the
            // client accumulates partial results and the spec says the final
            // result carries only what was not reported yet. A cancelled
            // request sends no partial batch: its single response is the
            // cancellation error.
            Some(token) => {
                if !self.is_cancelled() {
                    self.send_progress(token, WorkspaceDiagnosticReportPartialResult { items });
                }
                self.send_value(
                    req.id,
                    WorkspaceDiagnosticReportResult::Report(WorkspaceDiagnosticReport::default()),
                );
            }
            None => self.send_value(
                req.id,
                WorkspaceDiagnosticReportResult::Report(WorkspaceDiagnosticReport { items }),
            ),
        }
    }

    /// One full report for `uri` (see the module docs for the semantics).
    fn document_diagnostic_report(&mut self, uri: &Uri) -> DocumentDiagnosticReport {
        let Some(snapshot) = self.document_snapshot(uri) else {
            return full_report(None, Vec::new());
        };
        let diagnostics = self.document_diagnostics(uri, &snapshot.text, snapshot.generation);
        full_report(Some(snapshot.version.to_string()), diagnostics)
    }

    /// Full reports for every open document, or none when the client turned
    /// workspace diagnostics off (`workspaceDiagnostics` setting).
    ///
    /// Bound: open documents only. The request runs on a worker, so it never
    /// blocks the loop, but the index stores symbols, not analyses, so there
    /// is nothing cached to reuse for unopened files yet - index-backed
    /// workspace diagnostics is a later slice. Files with a cached analysis
    /// are open documents by construction (the cache lives in their
    /// open-document entry), so they are already included.
    fn workspace_diagnostic_items(&mut self) -> Vec<WorkspaceDocumentDiagnosticReport> {
        if !self.workspace_diagnostics_enabled() {
            return Vec::new();
        }
        let mut items = Vec::new();
        for snapshot in self.open_snapshots() {
            // Coarse cancellation stage between documents: the compiler
            // call for one document is not interruptible, but the loop over
            // the workspace is.
            if self.is_cancelled() {
                break;
            }
            let diagnostics =
                self.document_diagnostics(&snapshot.uri, &snapshot.text, snapshot.generation);
            items.push(WorkspaceDocumentDiagnosticReport::Full(
                WorkspaceFullDocumentDiagnosticReport {
                    uri: snapshot.uri,
                    version: Some(i64::from(snapshot.version)),
                    full_document_diagnostic_report: FullDocumentDiagnosticReport {
                        result_id: Some(snapshot.version.to_string()),
                        items: diagnostics,
                    },
                },
            ));
        }
        items
    }
}

fn full_report(result_id: Option<String>, items: Vec<Diagnostic>) -> DocumentDiagnosticReport {
    DocumentDiagnosticReport::Full(RelatedFullDocumentDiagnosticReport {
        related_documents: None,
        full_document_diagnostic_report: FullDocumentDiagnosticReport { result_id, items },
    })
}
