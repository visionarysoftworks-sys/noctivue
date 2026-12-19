//! Completion requests (`textDocument/completion`).
//!
//! Boundary: adapts the compiler's resolved-program completion candidates
//! into LSP items; nestpkg manifests get their own completion table.

use compiler::analysis::get_completions;
use lsp_server::Request;
use lsp_types::*;

use crate::convert::completion_to_lsp;
use crate::nestpkg;
use crate::worker::RequestContext;

impl RequestContext {
    pub(crate) fn handle_completion(&mut self, req: Request) {
        let params: CompletionParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid completion params: {error}"));
                return;
            }
        };
        let uri = params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;

        if nestpkg::is_nestpkg_uri(&uri) {
            let result = self
                .text_at(&uri)
                .map(|text| nestpkg::get_completions(&uri, &text, position))
                .unwrap_or_default();
            self.send_value(req.id, result);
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
        self.send_value(req.id, result);
    }
}
