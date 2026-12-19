//! Open-document state and text synchronization.
//!
//! Boundary: owns the open-document map - text, version, analysis generation
//! and the cached analysis for each URI - and applies `didOpen`/`didChange`/
//! `didClose`/`didSave`. The analysis pipeline itself is the compiler
//! frontend; the publish step is a [`ServerState`] helper in `server.rs`.
//!
//! Sync is incremental: `didChange` carries an ordered list of changes, each
//! optionally scoped by a UTF-16 range in the text produced by the previous
//! change ([`apply_content_changes`] via [`LineIndex`]). A change without a
//! range replaces the whole document, which is exactly what a FULL-sync
//! client sends - so both kinds of client work.
//!
//! # Analysis generations
//!
//! Analysis runs on worker threads ([`crate::worker`]), so a result computed
//! for an older text can finish *after* a newer edit arrived. Every open
//! document carries a server-assigned, globally monotonic `generation`,
//! bumped on open and on every change/invalidation. A worker may only write
//! the analysis cache (or publish push diagnostics) through
//! [`Documents::set_analysis_if_current`] with the generation it snapshotted:
//! a stale result is dropped instead of overwriting a newer one. The counter
//! is global, not per document, so closing and reopening the same URI cannot
//! resurrect an in-flight result with a recycled generation.

use std::collections::HashMap;

use compiler::analysis::AnalysisResult;
use lsp_server::Notification;
use lsp_types::{
    DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
    DidSaveTextDocumentParams, TextDocumentContentChangeEvent, Uri,
};

use crate::server::ServerState;
use crate::text::LineIndex;
use crate::worker::lock;

/// One open document: the client's current text, its version, its analysis
/// generation, and the analysis computed for that generation (if any).
pub(crate) struct OpenDocument {
    text: String,
    version: i32,
    generation: u64,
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

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn analysis(&self) -> Option<&AnalysisResult> {
        self.analysis.as_ref()
    }
}

/// Owned copy of one open document, taken under the documents lock so a
/// worker can keep working without holding it.
#[derive(Clone)]
pub(crate) struct DocumentSnapshot {
    pub(crate) uri: Uri,
    pub(crate) text: String,
    pub(crate) version: i32,
    pub(crate) generation: u64,
    pub(crate) analysis: Option<AnalysisResult>,
}

/// All documents the client currently has open.
pub(crate) struct Documents {
    open: HashMap<Uri, OpenDocument>,
    /// Monotonic generation source shared by every document (see the module
    /// docs for why it is not per document).
    next_generation: u64,
}

impl Documents {
    pub(crate) fn new() -> Self {
        Self {
            open: HashMap::new(),
            next_generation: 0,
        }
    }

    /// Assign a fresh generation. Called before any borrow of `open` so a
    /// missing document only wastes a number, never a generation.
    fn fresh_generation(&mut self) -> u64 {
        self.next_generation += 1;
        self.next_generation
    }

    /// Track a newly opened document. Returns its analysis generation.
    pub(crate) fn open(&mut self, uri: Uri, text: String, version: i32) -> u64 {
        let generation = self.fresh_generation();
        self.open.insert(
            uri,
            OpenDocument {
                text,
                version,
                generation,
                analysis: None,
            },
        );
        generation
    }

    /// Apply one `didChange` batch. Returns `None` when the document was
    /// never opened: incremental ranges cannot be applied without a base
    /// text, so the edit is dropped (the client violated the protocol).
    /// Otherwise the analysis cache is invalidated and the new generation
    /// is returned: any in-flight analysis of the old text is now stale.
    pub(crate) fn change(
        &mut self,
        uri: &Uri,
        version: i32,
        changes: &[TextDocumentContentChangeEvent],
    ) -> Option<u64> {
        if !self.open.contains_key(uri) {
            return None;
        }
        let generation = self.fresh_generation();
        let document = self.open.get_mut(uri)?;
        document.text = apply_content_changes(&document.text, changes);
        document.version = version;
        document.analysis = None;
        document.generation = generation;
        Some(generation)
    }

    /// Bump the generation after an out-of-band change (`didSave`, watched
    /// files): the text may be unchanged but the world it resolves against
    /// is not, so the cached analysis is dropped too. Returns the new
    /// generation, or `None` when the document is not open.
    pub(crate) fn invalidate(&mut self, uri: &Uri) -> Option<u64> {
        if !self.open.contains_key(uri) {
            return None;
        }
        let generation = self.fresh_generation();
        let document = self.open.get_mut(uri)?;
        document.analysis = None;
        document.generation = generation;
        Some(generation)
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

    pub(crate) fn generation(&self, uri: &Uri) -> Option<u64> {
        self.get(uri).map(OpenDocument::generation)
    }

    /// Store `analysis` only when `generation` is still the document's
    /// current one. Returns whether it was stored; a `false` means a newer
    /// edit superseded the result and it must be discarded.
    pub(crate) fn set_analysis_if_current(
        &mut self,
        uri: &Uri,
        generation: u64,
        analysis: Option<AnalysisResult>,
    ) -> bool {
        let Some(document) = self.open.get_mut(uri) else {
            return false;
        };
        if document.generation != generation {
            return false;
        }
        document.analysis = analysis;
        true
    }

    pub(crate) fn snapshot(&self, uri: &Uri) -> Option<DocumentSnapshot> {
        let document = self.get(uri)?;
        Some(DocumentSnapshot {
            uri: uri.clone(),
            text: document.text().to_string(),
            version: document.version(),
            generation: document.generation(),
            analysis: document.analysis().cloned(),
        })
    }

    pub(crate) fn snapshots(&self) -> Vec<DocumentSnapshot> {
        self.open
            .iter()
            .map(|(uri, document)| DocumentSnapshot {
                uri: uri.clone(),
                text: document.text().to_string(),
                version: document.version(),
                generation: document.generation(),
                analysis: document.analysis().cloned(),
            })
            .collect()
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
        let generation = {
            let mut documents = lock(&self.shared.documents);
            documents.open(uri.clone(), text.clone(), version)
        };
        // Open is not debounced: the first diagnostics should not wait.
        self.spawn_push_analysis(uri, version, text, generation, false);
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
        let changed = {
            let mut documents = lock(&self.shared.documents);
            // `change` invalidates the cached analysis and bumps the
            // generation: an in-flight push for the old text can no longer
            // publish or write the cache.
            documents
                .change(&uri, version, &params.content_changes)
                .and_then(|generation| {
                    let text = documents.get(&uri)?.text().to_string();
                    Some((text, generation))
                })
        };
        let Some((text, generation)) = changed else {
            eprintln!(
                "didChange for a document that was never opened: {}",
                uri.as_str()
            );
            return;
        };
        self.spawn_push_analysis(uri, version, text, generation, true);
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
        lock(&self.shared.documents).close(&uri);
        // A reopened document starts a new delta lineage.
        self.shared.clear_semantic_tokens(&uri);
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
        let saved = {
            let mut documents = lock(&self.shared.documents);
            documents.invalidate(&uri).and_then(|generation| {
                let document = documents.get(&uri)?;
                Some((document.version(), document.text().to_string(), generation))
            })
        };
        let Some((version, text, generation)) = saved else {
            return;
        };
        self.spawn_push_analysis(uri, version, text, generation, false);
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

    fn uri() -> Uri {
        "file:///t.nv".parse().unwrap()
    }

    fn analysis() -> AnalysisResult {
        compiler::analysis::analyze_file_with_roots("t.nv", "fn f():\n    1\n", &[])
    }

    /// The generation guard is what keeps a slow worker from publishing or
    /// caching the analysis of superseded text: once `didChange` bumped the
    /// generation, the old result must be rejected.
    #[test]
    fn stale_analysis_is_rejected_after_a_change() {
        let mut documents = Documents::new();
        let first = documents.open(uri(), "fn f():\n    1\n".to_string(), 1);
        assert!(documents.set_analysis_if_current(&uri(), first, Some(analysis())));
        assert!(documents
            .snapshot(&uri())
            .is_some_and(|s| s.analysis.is_some()));

        let second = documents
            .change(&uri(), 2, &[change(None, "fn f():\n    2\n")])
            .expect("open document changes");
        assert_ne!(first, second, "a change must bump the generation");
        // The change already cleared the cache; the stale write is refused.
        assert!(!documents.set_analysis_if_current(&uri(), first, Some(analysis())));
        assert!(documents
            .snapshot(&uri())
            .is_some_and(|s| s.analysis.is_none()));
        assert!(documents.set_analysis_if_current(&uri(), second, Some(analysis())));
    }

    /// A close + reopen must never let an in-flight result for the old
    /// document land in the new one: generations are global, not per URI.
    #[test]
    fn reopen_gets_a_fresh_generation() {
        let mut documents = Documents::new();
        let first = documents.open(uri(), "a".to_string(), 1);
        documents.close(&uri());
        let second = documents.open(uri(), "b".to_string(), 1);
        assert_ne!(first, second);
        assert!(!documents.set_analysis_if_current(&uri(), first, Some(analysis())));
        assert!(documents.set_analysis_if_current(&uri(), second, Some(analysis())));
    }

    /// `invalidate` (didSave / watched files) drops the cache but keeps the
    /// text and version.
    #[test]
    fn invalidate_keeps_text_and_drops_analysis() {
        let mut documents = Documents::new();
        let first = documents.open(uri(), "abc".to_string(), 7);
        assert!(documents.set_analysis_if_current(&uri(), first, Some(analysis())));
        let second = documents.invalidate(&uri()).expect("open document");
        assert_ne!(first, second);
        let snapshot = documents.snapshot(&uri()).expect("still open");
        assert_eq!(snapshot.text, "abc");
        assert_eq!(snapshot.version, 7);
        assert!(snapshot.analysis.is_none());
        assert!(documents
            .invalidate(&"file:///other.nv".parse().unwrap())
            .is_none());
    }
}
