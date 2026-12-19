//! Signature help (`textDocument/signatureHelp`).
//!
//! Boundary: a small, honest table of builtin callables for now; the real
//! callable lookup moves to the analysis/index in a later slice.

use lsp_server::Request;
use lsp_types::*;

use crate::worker::RequestContext;

impl RequestContext {
    pub(crate) fn handle_signature_help(&mut self, req: Request) {
        let params: SignatureHelpParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid signature help params: {error}"));
                return;
            }
        };
        let uri = params.text_document_position_params.text_document.uri;
        let result = self.text_at(&uri).and_then(|text| {
            let prefix = text_before(&text, params.text_document_position_params.position);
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
        self.send_value(req.id, result);
    }
}

fn text_before(text: &str, position: Position) -> String {
    text.lines()
        .take(position.line as usize + 1)
        .collect::<Vec<_>>()
        .join("\n")
}
