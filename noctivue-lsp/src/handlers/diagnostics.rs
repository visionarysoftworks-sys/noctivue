//! Pull diagnostics: `textDocument/diagnostic` and `workspace/diagnostic`.
//!
//! Boundary: shapes the reports; the analysis itself is the shared pipeline
//! in `worker.rs` ([`crate::worker::Shared::document_diagnostics`] /
//! [`crate::worker::Shared::file_diagnostics`]), so pull and push can never
//! disagree about what the compiler (or the linter) said.
//!
//! Semantics (LSP 3.17 pull model):
//! - `textDocument/diagnostic` returns a FULL report whose `resultId` is the
//!   open document's version as a string. `previousResultId` is accepted but
//!   never answered with `unchanged`: a pull re-runs the pipeline (per-version
//!   result caching is a later optimization), and claiming "unchanged" for
//!   a version we did not compare could hide new diagnostics.
//! - Only open documents are analyzed by `textDocument/diagnostic`. A
//!   document the server does not track has no text or version, so it yields
//!   an empty full report - the same lifecycle as the push path's clear on
//!   close.
//! - The pipeline has no fallible step (compiler errors are diagnostics,
//!   nestpkg parse errors are diagnostics), so there is no error report:
//!   `items: []` always means "nothing to report", never "retry later". A
//!   request that cannot even be parsed is answered with an LSP error.
//! - `workspace/diagnostic` reports every open document first, then the
//!   indexed `.nv` files that are not open: each is read from disk and run
//!   through the same pipeline (compiler + lint), bounded by
//!   `workspaceMaxFiles` (default 500) per request. The index snapshot is
//!   copied out of its lock before any file is read. A cold sweep of hundreds
//!   of files is slow by nature - `$/progress` batches and a per-file
//!   cancellation check are the mitigations, and a cancelled request answers
//!   `RequestCanceled` instead of finishing. While the background index build
//!   is still running there is no snapshot to sweep, so only open documents
//!   are reported.
//! - Report selection for the sweep: when the client sent `previousResultIds`
//!   every analyzed file is reported even with zero items (the client can
//!   then clear stale squiggles); otherwise only files with items are
//!   reported, keeping the report small. Open documents always get a report.
//!   Unopened files carry no version and no result id - this server never
//!   answers "unchanged".
//! - With a `partialResultToken` the reports stream as `$/progress` batches
//!   of [`WORKSPACE_DIAGNOSTIC_BATCH`] and the final response is empty, as
//!   the spec prescribes; without one the final response carries everything.

use std::collections::HashSet;
use std::path::PathBuf;

use lsp_server::{ErrorCode, Request, RequestId};
use lsp_types::*;

use crate::convert::{fs_path_to_uri, uri_to_fs_path};
use crate::worker::RequestContext;
use crate::workspace::normalize_path;

/// How many workspace reports go into one `$/progress` batch.
const WORKSPACE_DIAGNOSTIC_BATCH: usize = 20;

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
        let id = req.id;
        let token = params.partial_result_params.partial_result_token.clone();
        // A client that sent previous result ids already knows the files it
        // saw; it needs a report for each (even clean) one to clear stale
        // squiggles. A fresh client only needs the files that have items.
        let report_every_file = !params.previous_result_ids.is_empty();
        let mut collected: Vec<WorkspaceDocumentDiagnosticReport> = Vec::new();
        let mut batch: Vec<WorkspaceDocumentDiagnosticReport> = Vec::new();

        if self.workspace_diagnostics_enabled() {
            // Open documents first: the user is looking at those, and their
            // report always carries the version (sorted for determinism; the
            // open map itself is unordered).
            let mut open = self.open_snapshots();
            open.sort_by(|a, b| a.uri.as_str().cmp(b.uri.as_str()));
            let open_paths: HashSet<PathBuf> = open
                .iter()
                .filter_map(|snapshot| {
                    uri_to_fs_path(snapshot.uri.as_str()).map(|path| normalize_path(&path))
                })
                .collect();
            for snapshot in open {
                if self.is_cancelled() {
                    return self.send_cancelled(id);
                }
                let diagnostics =
                    self.document_diagnostics(&snapshot.uri, &snapshot.text, snapshot.generation);
                let report = full_workspace_report(
                    snapshot.uri,
                    Some(i64::from(snapshot.version)),
                    Some(snapshot.version.to_string()),
                    diagnostics,
                );
                self.push_report(token.as_ref(), &mut batch, &mut collected, report);
            }

            // Then indexed files that are not open. The index entry list is
            // copied out (paths only) before any file is read or analyzed.
            let max_files = self.workspace_max_files();
            let mut analyzed = 0usize;
            for (path, _package_root) in self.index_file_paths().unwrap_or_default() {
                if analyzed >= max_files {
                    break;
                }
                if path.extension().and_then(|extension| extension.to_str()) != Some("nv") {
                    continue;
                }
                if open_paths.contains(&normalize_path(&path)) {
                    continue;
                }
                if self.is_cancelled() {
                    return self.send_cancelled(id);
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue; // deleted or unreadable since it was indexed
                };
                let Ok(uri) = fs_path_to_uri(&path).parse::<Uri>() else {
                    continue;
                };
                analyzed += 1;
                let diagnostics = self.file_diagnostics(&uri, &text);
                if report_every_file || !diagnostics.is_empty() {
                    let report = full_workspace_report(uri, None, None, diagnostics);
                    self.push_report(token.as_ref(), &mut batch, &mut collected, report);
                }
            }
        }

        match token {
            Some(token) => {
                self.flush_batch(&token, &mut batch);
                self.send_value(
                    id,
                    WorkspaceDiagnosticReportResult::Report(WorkspaceDiagnosticReport::default()),
                );
            }
            None => self.send_value(
                id,
                WorkspaceDiagnosticReportResult::Report(WorkspaceDiagnosticReport {
                    items: collected,
                }),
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

    /// Queue one report: streamed in `$/progress` batches when the client
    /// supplied a partial result token, else accumulated for the final answer.
    fn push_report(
        &self,
        token: Option<&ProgressToken>,
        batch: &mut Vec<WorkspaceDocumentDiagnosticReport>,
        collected: &mut Vec<WorkspaceDocumentDiagnosticReport>,
        report: WorkspaceDocumentDiagnosticReport,
    ) {
        let Some(token) = token else {
            collected.push(report);
            return;
        };
        batch.push(report);
        if batch.len() >= WORKSPACE_DIAGNOSTIC_BATCH {
            self.flush_batch(token, batch);
        }
    }

    /// Send the queued reports as one `$/progress` batch (nothing when empty).
    fn flush_batch(
        &self,
        token: &ProgressToken,
        batch: &mut Vec<WorkspaceDocumentDiagnosticReport>,
    ) {
        if batch.is_empty() {
            return;
        }
        let items = std::mem::take(batch);
        self.send_progress(
            token.clone(),
            WorkspaceDiagnosticReportPartialResult { items },
        );
    }

    /// Abort a long workspace sweep: the spec answer for a cancelled request.
    fn send_cancelled(&mut self, id: RequestId) {
        self.send_error_code(
            id,
            ErrorCode::RequestCanceled,
            "request cancelled".to_string(),
        );
    }
}

fn full_workspace_report(
    uri: Uri,
    version: Option<i64>,
    result_id: Option<String>,
    items: Vec<Diagnostic>,
) -> WorkspaceDocumentDiagnosticReport {
    WorkspaceDocumentDiagnosticReport::Full(WorkspaceFullDocumentDiagnosticReport {
        uri,
        version,
        full_document_diagnostic_report: FullDocumentDiagnosticReport { result_id, items },
    })
}

fn full_report(result_id: Option<String>, items: Vec<Diagnostic>) -> DocumentDiagnosticReport {
    DocumentDiagnosticReport::Full(RelatedFullDocumentDiagnosticReport {
        related_documents: None,
        full_document_diagnostic_report: FullDocumentDiagnosticReport { result_id, items },
    })
}
