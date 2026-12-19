//! Editing requests: references, rename, formatting and code actions.
//!
//! Boundary: text-range operations on the open document. References and
//! rename are deliberately same-file word matches for now (cross-file goes
//! through the index in a later slice); formatting normalizes trailing
//! whitespace for `.nv` and delegates to `nestpkg` for manifests. Every
//! position/range conversion goes through `text::LineIndex` (UTF-16).

use std::collections::HashMap;

use lsp_server::Request;
use lsp_types::*;

use crate::nestpkg;
use crate::text::LineIndex;
use crate::worker::RequestContext;

impl RequestContext {
    pub(crate) fn handle_references(&mut self, req: Request) {
        let params: ReferenceParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid references params: {error}"));
                return;
            }
        };
        let uri = params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;
        let result = self
            .text_at(&uri)
            .map(|text| {
                let word = word_at(&text, position);
                occurrences(&text, &word)
                    .into_iter()
                    .map(|range| Location::new(uri.clone(), range))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        self.send_value(req.id, result);
    }

    pub(crate) fn handle_rename(&mut self, req: Request) {
        let params: RenameParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid rename params: {error}"));
                return;
            }
        };
        let uri = params.text_document_position.text_document.uri;
        let result = self.text_at(&uri).map(|text| {
            let old = word_at(&text, params.text_document_position.position);
            let edits = occurrences(&text, &old)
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
        self.send_value(req.id, result);
    }

    pub(crate) fn handle_formatting(&mut self, req: Request) {
        let params: DocumentFormattingParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid formatting params: {error}"));
                return;
            }
        };
        let uri = params.text_document.uri;
        let result = self
            .text_at(&uri)
            .map(|text| {
                if nestpkg::is_nestpkg_uri(&uri) {
                    return nestpkg::formatting(&uri, &text);
                }
                let formatted = text
                    .lines()
                    .map(|line| line.trim_end())
                    .collect::<Vec<_>>()
                    .join("\n")
                    + "\n";
                vec![TextEdit {
                    range: full_range(&text),
                    new_text: formatted,
                }]
            })
            .unwrap_or_default();
        self.send_value(req.id, result);
    }

    pub(crate) fn handle_code_action(&mut self, req: Request) {
        let _params: CodeActionParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid code action params: {error}"));
                return;
            }
        };
        let result: Vec<CodeActionOrCommand> = Vec::new();
        self.send_value(req.id, result);
    }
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
}
