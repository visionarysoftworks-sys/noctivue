//! Open-document state and text synchronization.
//!
//! Boundary: owns the open-document map - text, version and the cached
//! analysis for each URI - and applies `didOpen`/`didChange`/`didClose`/
//! `didSave`. The analysis pipeline itself is the compiler frontend; the
//! publish step is a [`ServerState`] helper in `server.rs`.
//!
//! Sync is incremental: `didChange` carries an ordered list of changes, each
//! optionally scoped by a UTF-16 range in the text produced by the previous
//! change ([`apply_content_changes`] via [`LineIndex`]). A change without a
//! range replaces the whole document, which is exactly what a FULL-sync
//! client sends - so both kinds of client work.

use std::collections::HashMap;

use compiler::analysis::AnalysisResult;
use lsp_server::Notification;
use lsp_types::{
    DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    DidSaveTextDocumentParams, TextDocumentContentChangeEvent, Uri,
};

use crate::server::ServerState;
use crate::text::LineIndex;

/// One open document: the client's current text, its version, and the
/// analysis computed for that version (if any).
pub(crate) struct OpenDocument {
    text: String,
    version: i32,
    /// `None` for nestpkg manifests/locks and `.nvir`/`.nvc` artifacts,
    /// which ride different pipelines (or none).
    analysis: Option<AnalysisResult>,
}

impl OpenDocument {
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn version(&self) -> i32 {
        self.version
    }

    pub(crate) fn analysis(&self) -> Option<&AnalysisResult> {
        self.analysis.as_ref()
    }
}

/// All documents the client currently has open.
pub(crate) struct Documents {
    open: HashMap<Uri, OpenDocument>,
}

impl Documents {
    pub(crate) fn new() -> Self {
        Self {
            open: HashMap::new(),
        }
    }

    pub(crate) fn open(&mut self, uri: Uri, text: String, version: i32) {
        self.open.insert(
            uri,
            OpenDocument {
                text,
                version,
                analysis: None,
            },
        );
    }

    /// Apply one `didChange` batch. Returns `false` when the document was
    /// never opened: incremental ranges cannot be applied without a base
    /// text, so the edit is dropped (the client violated the protocol).
    pub(crate) fn change(
        &mut self,
        uri: &Uri,
        version: i32,
        changes: &[TextDocumentContentChangeEvent],
    ) -> bool {
        let Some(document) = self.open.get_mut(uri) else {
            return false;
        };
        document.text = apply_content_changes(&document.text, changes);
        document.version = version;
        document.analysis = None;
        true
    }

    pub(crate) fn close(&mut self, uri: &Uri) {
        self.open.remove(uri);
    }

    pub(crate) fn get(&self, uri: &Uri) -> Option<&OpenDocument> {
        self.open.get(uri)
    }

    pub(crate) fn text(&self, uri: &Uri) -> Option<&str> {
        self.get(uri).map(OpenDocument::text)
    }

    pub(crate) fn analysis(&self, uri: &Uri) -> Option<&AnalysisResult> {
        self.get(uri)?.analysis()
    }

    pub(crate) fn set_analysis(&mut self, uri: &Uri, analysis: Option<AnalysisResult>) {
        if let Some(document) = self.open.get_mut(uri) {
            document.analysis = analysis;
        }
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&Uri, &OpenDocument)> {
        self.open.iter()
    }
}

/// Apply an ordered `contentChanges` batch to `text`.
///
/// Per the LSP spec each change applies to the result of the previous one:
/// - with a `range`, the UTF-16 range of the *current* text is replaced
///   (positions go through [`LineIndex`]: columns clamp to the line,
///   surrogate-pair interiors round down, a line past the end clamps to the
///   end of the text);
/// - without a `range`, the change carries the whole document and replaces
///   everything.
pub(crate) fn apply_content_changes(
    text: &str,
    changes: &[TextDocumentContentChangeEvent],
) -> String {
    let mut current = text.to_string();
    for change in changes {
        match change.range {
            Some(range) => {
                let index = LineIndex::new(&current);
                let start = index
                    .position_to_byte(&current, range.start)
                    .unwrap_or(current.len());
                let end = index
                    .position_to_byte(&current, range.end)
                    .unwrap_or(current.len());
                let (start, end) = if start <= end {
                    (start, end)
                } else {
                    (end, start)
                };
                current.replace_range(start..end, &change.text);
            }
            None => current = change.text.clone(),
        }
    }
    current
}

impl ServerState {
    pub(crate) fn handle_did_open(&mut self, notif: Notification) {
        let params: DidOpenTextDocumentParams = match serde_json::from_value(notif.params) {
            Ok(params) => params,
            Err(error) => {
                eprintln!("Failed to parse didOpen params: {error}");
                return;
            }
        };
        let uri = params.text_document.uri;
        let version = params.text_document.version;
        let text = params.text_document.text;
        self.documents.open(uri.clone(), text.clone(), version);
        self.analyze_and_publish(&uri, version, &text);
    }

    pub(crate) fn handle_did_change(&mut self, notif: Notification) {
        let params: DidChangeTextDocumentParams = match serde_json::from_value(notif.params) {
            Ok(params) => params,
            Err(error) => {
                eprintln!("Failed to parse didChange params: {error}");
                return;
            }
        };
        let uri = params.text_document.uri;
        let version = params.text_document.version;
        if !self
            .documents
            .change(&uri, version, &params.content_changes)
        {
            eprintln!(
                "didChange for a document that was never opened: {}",
                uri.as_str()
            );
            return;
        }
        if let Some(text) = self.documents.text(&uri).map(str::to_owned) {
            self.analyze_and_publish(&uri, version, &text);
        }
    }

    pub(crate) fn handle_did_close(&mut self, notif: Notification) {
        let params: DidCloseTextDocumentParams = match serde_json::from_value(notif.params) {
            Ok(params) => params,
            Err(error) => {
                eprintln!("Failed to parse didClose params: {error}");
                return;
            }
        };
        let uri = params.text_document.uri;
        self.documents.close(&uri);
        self.publish_diagnostics(&uri, None, Vec::new());
    }

    /// `didSave` always re-runs analysis instead of trusting the cached
    /// result: the notification carries no version, and a save can change
    /// what the document resolves against (a dependency edited on disk,
    /// generated files) without changing the open text or its version. The
    /// cost is one analysis per save, which the cache absorbs for every
    /// request. `include_text` is false, so the in-memory text is used.
    pub(crate) fn handle_did_save(&mut self, notif: Notification) {
        let params: DidSaveTextDocumentParams = match serde_json::from_value(notif.params) {
            Ok(params) => params,
            Err(error) => {
                eprintln!("Failed to parse didSave params: {error}");
                return;
            }
        };
        let uri = params.text_document.uri;
        let Some(document) = self.documents.get(&uri) else {
            return;
        };
        let version = document.version();
        let text = document.text().to_string();
        self.analyze_and_publish(&uri, version, &text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_types::{Position, Range};

    fn change(range: Option<Range>, text: &str) -> TextDocumentContentChangeEvent {
        TextDocumentContentChangeEvent {
            range,
            range_length: None,
            text: text.to_string(),
        }
    }

    fn range(start_line: u32, start_char: u32, end_line: u32, end_char: u32) -> Range {
        Range::new(
            Position::new(start_line, start_char),
            Position::new(end_line, end_char),
        )
    }

    #[test]
    fn ranged_changes_apply_in_order() {
        let text = "fn add(a: Int):\n    a\n";
        // After the first change the line is `fn add2(a: Int):`, so the
        // second range (11..14) only hits `Int` if it is resolved against
        // the intermediate text - not the original (where 11..14 is `nt)`).
        let changes = vec![
            change(Some(range(0, 3, 0, 6)), "add2"),
            change(Some(range(0, 11, 0, 14)), "Int64"),
        ];
        assert_eq!(
            apply_content_changes(text, &changes),
            "fn add2(a: Int64):\n    a\n"
        );
    }

    #[test]
    fn full_replacement_then_ranged_change() {
        let changes = vec![
            change(None, "hello world"),
            change(Some(range(0, 6, 0, 11)), "there"),
        ];
        assert_eq!(apply_content_changes("ignored", &changes), "hello there");
    }

    #[test]
    fn ranges_are_utf16_code_units() {
        // `😀` is 4 bytes but 2 UTF-16 units: 3..4 covers `b`.
        let changes = vec![change(Some(range(0, 3, 0, 4)), "c")];
        assert_eq!(apply_content_changes("a😀b", &changes), "a😀c");
        // A column inside the surrogate pair rounds down to its start.
        let changes = vec![change(Some(range(0, 2, 0, 4)), "X")];
        assert_eq!(apply_content_changes("a😀b", &changes), "aX");
    }

    #[test]
    fn out_of_bounds_ranges_clamp() {
        // Line past the end clamps to the end of the text (insert).
        let changes = vec![change(Some(range(9, 0, 9, 0)), "!")];
        assert_eq!(apply_content_changes("abc", &changes), "abc!");
        // Inverted ranges are normalized instead of panicking.
        let changes = vec![change(Some(range(0, 3, 0, 1)), "X")];
        assert_eq!(apply_content_changes("abcd", &changes), "aXd");
    }

    #[test]
    fn empty_batch_keeps_text() {
        assert_eq!(apply_content_changes("abc", &[]), "abc");
    }
}
