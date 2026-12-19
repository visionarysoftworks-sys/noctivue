//! Editing requests: references, rename, formatting (full/range/on-type),
//! document highlight and code actions.
//!
//! Boundary: text-range operations on the open document. `.nv` formatting is
//! the real `noct-fmt` v2 AST printer (never partial: a refusal answers
//! `null`); nestpkg files keep their canonical `serialize_*` formatting.
//! Every position/range conversion goes through `text::LineIndex` (UTF-16).
//!
//! # References and rename
//!
//! When the workspace index is ready, the symbol at the cursor is resolved
//! with `index.definition` and the files searched are the defining ones plus
//! every file that transitively imports one - the same import closure the
//! compiler links. Hits are whole-word occurrences of the word; occurrences
//! inside comments and string/char literals are excluded by lexing the file
//! with `compiler::lexer` and dropping tokens whose span covers the hit
//! (best effort: interpolation expressions are still searched, and a file
//! that fails to lex cleanly keeps only its word boundaries as a filter).
//! `includeDeclaration` (references) controls whether the declaration
//! occurrence is reported; rename always renames the declaration too.
//!
//! Fallbacks, stated rather than hidden:
//! - Index not ready: references keep the same-document word scan.
//! - Index not ready and rename: a local-scope binding (`let`, parameter,
//!   for/match binding) is renamed in-document - it cannot escape the file -
//!   and anything else is refused with `null` (a cross-file symbol renamed
//!   in one file would be wrong). The reason is logged to the Output panel.
//! - `prepareRename` validates that the cursor is on a word.
//!
//! # Range formatting
//!
//! The formatter is whole-document by design (`format_v2` gates on
//! AST-equivalence and idempotency of the complete output), so
//! `textDocument/rangeFormatting` formats the whole document and then keeps
//! the result only when the *entire* change lies inside the requested range.
//! The change is reduced to one minimal edit (common prefix/suffix trimmed);
//! if that edit sticks out of the range - i.e. formatting would also touch
//! text outside it - the request answers `null` instead of returning a
//! partial format. nestpkg manifests are not range-formatted (`null`): their
//! canonical serializers rewrite the whole file.
//!
//! # On-type formatting
//!
//! Trigger characters are `\n` and `}` (advertised in `server.rs`).
//! Deterministic, no AST: one level is four spaces (the canonical Noctivue
//! indent; `options` is ignored), edits only ever replace the leading
//! whitespace of one line.
//! - `\n`: the new line gets the previous non-blank line's indent, plus one
//!   level when that line ends with `:` (a block opener); no previous line
//!   means column 0.
//! - `}`: when the line starts with `}`, it dedents to the nearest preceding
//!   non-blank line that ends with `:` and is indented at most as deep as the
//!   `}` line (the matching opener); none found means column 0.
//!
//! # Document highlight
//!
//! Highlight is the word at the position and every whole-word occurrence of
//! it in the document, always kind `Text`. Read/Write classification would
//! need name resolution (an occurrence in an assignment target is not a write
//! if it is a field read, and vice versa), so the honest protocol default is
//! used instead of a guess.
//!
//! # Code actions
//!
//! Two families, filtered by the request's `context.only` kinds:
//! - `quickfix` for compiler diagnostics touching the requested range that
//!   carry a `suggested_fix` (the edit replaces the suggestion span with its
//!   replacement), and for lint warnings with an autofix in range;
//! - `source.fixAll.noctivue-lint`, one per document, applying every lint
//!   autofix at once (right-to-left so earlier edits keep their offsets).
//!
//! "Touching the range" is overlap, inclusive at the edges: a cursor sitting
//! exactly on a diagnostic still selects it. Nothing applies means `[]`.

use std::collections::HashMap;

use compiler::analysis::{find_definition_at, DefinitionKind};
use compiler::diagnostics::Span;
use lsp_server::Request;
use lsp_types::*;

use crate::convert::{diagnostic_to_lsp, line_position, span_to_range, uri_to_fs_path};
use crate::nestpkg;
use crate::server::log_message;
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
        let include_declaration = params.context.include_declaration;
        let result = match self.text_at(&uri) {
            Some(text) => self.reference_locations(&uri, &text, position, include_declaration),
            None => Vec::new(),
        };
        self.send_value(req.id, result);
    }

    /// Index-backed references; same-document when the index is not ready.
    fn reference_locations(
        &self,
        uri: &Uri,
        text: &str,
        position: Position,
        include_declaration: bool,
    ) -> Vec<Location> {
        let word = word_at(text, position);
        if word.is_empty() {
            return Vec::new();
        }
        if let Some(from) = uri_to_fs_path(uri.as_str()) {
            if let Some(scope) = self.index_reference_scope(&word, &from) {
                if !scope.files.is_empty() {
                    let mut locations = Vec::new();
                    for path in &scope.files {
                        let Some((target_uri, source)) = self.target_source(path) else {
                            continue;
                        };
                        let excluded = if include_declaration {
                            Vec::new()
                        } else {
                            declaration_spans(&scope.definitions, path, &source)
                        };
                        for range in reference_ranges(&source, &word, &excluded) {
                            locations.push(Location::new(target_uri.clone(), range));
                        }
                    }
                    return locations;
                }
            }
        }
        // Same-document fallback (index not ready, or no declaration known).
        occurrences(text, &word)
            .into_iter()
            .map(|range| Location::new(uri.clone(), range))
            .collect()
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
        let position = params.text_document_position.position;
        let result = self.rename_workspace_edit(&uri, position, &params.new_name);
        self.send_value(req.id, result);
    }

    pub(crate) fn handle_prepare_rename(&mut self, req: Request) {
        let params: TextDocumentPositionParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid prepareRename params: {error}"));
                return;
            }
        };
        let uri = params.text_document.uri;
        let result = self.text_at(&uri).and_then(|text| {
            let (word, start, end) = word_span_at(&text, params.position)?;
            if word.is_empty() {
                return None;
            }
            Some(PrepareRenameResponse::Range(
                LineIndex::new(&text).byte_range_to_range(&text, start, end),
            ))
        });
        self.send_value(req.id, result);
    }

    /// Cross-file rename from the reference set, or an in-document rename
    /// when the name is a local binding. `None` (with a logged reason) when
    /// neither can be guaranteed.
    // `WorkspaceEdit.changes` is keyed by `Uri`, whose protocol type has
    // interior mutability; the map never mutates a key in place.
    #[allow(clippy::mutable_key_type)]
    fn rename_workspace_edit(
        &self,
        uri: &Uri,
        position: Position,
        new_name: &str,
    ) -> Option<WorkspaceEdit> {
        let text = self.text_at(uri)?;
        let word = word_at(&text, position);
        if word.is_empty() {
            return None;
        }
        // A local-scope binding cannot be referenced from another file: the
        // same-document rename is exact, and it must not be widened by a
        // same-named top-level symbol the index would report.
        if let Some(analysis) = self.cached_analysis(uri) {
            if let Some(definition) = find_definition_at(
                &analysis.resolved,
                &analysis.typed,
                &analysis.source,
                line_position(position),
            ) {
                if matches!(
                    definition.kind,
                    DefinitionKind::Local
                        | DefinitionKind::Param
                        | DefinitionKind::ForBinding
                        | DefinitionKind::PatternBinding
                ) {
                    return Some(single_file_edit(uri, &text, &word, new_name));
                }
            }
        }
        if let Some(from) = uri_to_fs_path(uri.as_str()) {
            if let Some(scope) = self.index_reference_scope(&word, &from) {
                if !scope.files.is_empty() {
                    let mut changes: HashMap<Uri, Vec<TextEdit>> = HashMap::new();
                    for path in &scope.files {
                        let Some((target_uri, source)) = self.target_source(path) else {
                            continue;
                        };
                        let edits: Vec<TextEdit> = reference_ranges(&source, &word, &[])
                            .into_iter()
                            .map(|range| TextEdit {
                                range,
                                new_text: new_name.to_string(),
                            })
                            .collect();
                        if !edits.is_empty() {
                            changes.entry(target_uri).or_default().extend(edits);
                        }
                    }
                    if !changes.is_empty() {
                        return Some(WorkspaceEdit {
                            changes: Some(changes),
                            ..Default::default()
                        });
                    }
                }
            }
        }
        log_message(
            &self.sender,
            2,
            format!(
                "rename refused for `{word}`: workspace index not ready and the symbol is not file-local"
            ),
        );
        None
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
        let result: Option<Vec<TextEdit>> = match self.text_at(&uri) {
            None => None,
            Some(text) if nestpkg::is_nestpkg_uri(&uri) => Some(nestpkg::formatting(&uri, &text)),
            Some(text) => match noct_fmt::format_v2(&text) {
                // One full-document edit, and only when something changed:
                // an already-canonical file answers with no edits.
                Ok(formatted) if formatted != text => Some(vec![TextEdit {
                    range: full_range(&text),
                    new_text: formatted,
                }]),
                Ok(_) => Some(Vec::new()),
                // The formatter refused (parse errors, tabs, a gate failure):
                // answer null - never a partial format - and say why.
                Err(error) => {
                    log_message(
                        &self.sender,
                        1,
                        format!(
                            "noct fmt refused to format {}: {}",
                            uri.as_str(),
                            error.message
                        ),
                    );
                    None
                }
            },
        };
        self.send_value(req.id, result);
    }

    pub(crate) fn handle_range_formatting(&mut self, req: Request) {
        let params: DocumentRangeFormattingParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid range formatting params: {error}"));
                return;
            }
        };
        let uri = params.text_document.uri;
        let range = params.range;
        let result: Option<Vec<TextEdit>> = match self.text_at(&uri) {
            None => None,
            // nestpkg serializers rewrite the whole file; a range edit would
            // be a slice of a canonicalization they do not expose.
            Some(_) if nestpkg::is_nestpkg_uri(&uri) => None,
            Some(text) => match noct_fmt::format_v2(&text) {
                Ok(formatted) if formatted == text => Some(Vec::new()),
                Ok(formatted) => {
                    let edit = minimal_edit(&text, &formatted);
                    // Honest range semantics: keep the edit only when the
                    // whole change is inside the requested range. A change
                    // straddling the boundary is dropped, never truncated.
                    if range_contains(&range, &edit.range) {
                        Some(vec![edit])
                    } else {
                        None
                    }
                }
                Err(error) => {
                    log_message(
                        &self.sender,
                        1,
                        format!(
                            "noct fmt refused to format {} (range): {}",
                            uri.as_str(),
                            error.message
                        ),
                    );
                    None
                }
            },
        };
        self.send_value(req.id, result);
    }

    pub(crate) fn handle_on_type_formatting(&mut self, req: Request) {
        let params: DocumentOnTypeFormattingParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(
                    req.id,
                    format!("Invalid on-type formatting params: {error}"),
                );
                return;
            }
        };
        let uri = params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;
        let ch = params.ch;
        // nestpkg files have no colon-block grammar; leave them untouched.
        let result = self.text_at(&uri).and_then(|text| {
            if nestpkg::is_nestpkg_uri(&uri) {
                None
            } else {
                on_type_edits(&text, position, &ch)
            }
        });
        self.send_value(req.id, result);
    }

    pub(crate) fn handle_document_highlight(&mut self, req: Request) {
        let params: DocumentHighlightParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(
                    req.id,
                    format!("Invalid document highlight params: {error}"),
                );
                return;
            }
        };
        let uri = params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;
        let result: Option<Vec<DocumentHighlight>> = self.text_at(&uri).and_then(|text| {
            let word = word_at(&text, position);
            let highlights: Vec<DocumentHighlight> = occurrences(&text, &word)
                .into_iter()
                .map(|range| DocumentHighlight {
                    range,
                    // See the module docs: Text is the honest default without
                    // name resolution.
                    kind: Some(DocumentHighlightKind::TEXT),
                })
                .collect();
            if highlights.is_empty() {
                None
            } else {
                Some(highlights)
            }
        });
        self.send_value(req.id, result);
    }

    pub(crate) fn handle_code_action(&mut self, req: Request) {
        let params: CodeActionParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid code action params: {error}"));
                return;
            }
        };
        let actions = self.code_actions(&params);
        self.send_value(req.id, actions);
    }

    /// Quick fixes for the diagnostics touching `params.range` (compiler
    /// suggested fixes and lint autofixes), plus the document-wide lint
    /// fix-all (see the module docs).
    fn code_actions(&self, params: &CodeActionParams) -> Vec<CodeActionOrCommand> {
        let uri = &params.text_document.uri;
        let Some(text) = self.text_at(uri) else {
            return Vec::new();
        };
        let only = params.context.only.as_deref();
        let mut actions = Vec::new();

        if kind_requested(only, &CodeActionKind::QUICKFIX) {
            if let Some(analysis) = self.cached_analysis(uri) {
                for diagnostic in &analysis.diagnostics {
                    let Some(fix) = &diagnostic.suggested_fix else {
                        continue;
                    };
                    let fix_range = span_to_range(&analysis.source, &fix.span);
                    // Anchor on the primary label: that is where the editor
                    // draws the squiggle the action was invoked on.
                    let anchor = diagnostic
                        .labels
                        .first()
                        .map(|label| span_to_range(&analysis.source, &label.span))
                        .unwrap_or_else(|| fix_range.clone());
                    if !ranges_overlap(&params.range, &anchor) {
                        continue;
                    }
                    actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                        title: fix.message.clone(),
                        kind: Some(CodeActionKind::QUICKFIX),
                        diagnostics: Some(vec![diagnostic_to_lsp(
                            &analysis.source,
                            uri,
                            diagnostic,
                        )]),
                        edit: Some(workspace_edit(
                            uri,
                            vec![TextEdit {
                                range: fix_range,
                                new_text: fix.replacement.clone(),
                            }],
                        )),
                        is_preferred: Some(true),
                        ..Default::default()
                    }));
                }
            }
        }

        // Lint fixes: one quickfix per warning with an autofix in range, and
        // the fix-all source action over every autofix of the document.
        // Manifests and build artifacts are not `.nv` source: the linter has
        // nothing honest to say about them.
        let warnings = if nestpkg::is_nestpkg_uri(uri) || crate::server::is_artifact_uri(uri) {
            Vec::new()
        } else {
            crate::lint::lint(uri, &text)
        };
        let mut fix_all_edits: Vec<TextEdit> = Vec::new();
        for warning in &warnings {
            let Some(fix) = &warning.fix else {
                continue;
            };
            let range = crate::lint::warning_range(&text, warning);
            let replaced = text.get(fix.start..fix.end).unwrap_or("");
            fix_all_edits.push(TextEdit {
                range: range.clone(),
                new_text: fix.replacement.clone(),
            });
            if !kind_requested(only, &CodeActionKind::QUICKFIX)
                || !ranges_overlap(&params.range, &range)
            {
                continue;
            }
            actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                title: format!(
                    "{}: replace `{replaced}` with `{}`",
                    warning.rule, fix.replacement
                ),
                kind: Some(CodeActionKind::QUICKFIX),
                diagnostics: Some(vec![crate::lint::warning_to_diagnostic(&text, warning)]),
                edit: Some(workspace_edit(
                    uri,
                    vec![TextEdit {
                        range,
                        new_text: fix.replacement.clone(),
                    }],
                )),
                is_preferred: Some(true),
                ..Default::default()
            }));
        }
        if !fix_all_edits.is_empty() && kind_requested(only, &LINT_FIX_ALL_KIND) {
            // Right-to-left: a later edit must never shift an earlier one.
            fix_all_edits.sort_by(|left, right| {
                right
                    .range
                    .start
                    .cmp(&left.range.start)
                    .then(right.range.end.cmp(&left.range.end))
            });
            actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                title: "Fix all noctivue lint warnings".to_string(),
                kind: Some(LINT_FIX_ALL_KIND),
                edit: Some(workspace_edit(uri, fix_all_edits)),
                ..Default::default()
            }));
        }
        actions
    }
}

/// Server-specific extension of `source.fixAll`: every autofix of one
/// document at once.
const LINT_FIX_ALL_KIND: CodeActionKind = CodeActionKind::new("source.fixAll.noctivue-lint");

/// LSP kind matching: a requested kind selects an action when it equals the
/// action's kind or is an ancestor of it (`quickfix` selects
/// `quickfix.something`). An absent or empty list selects everything.
fn kind_requested(only: Option<&[CodeActionKind]>, kind: &CodeActionKind) -> bool {
    let Some(only) = only else {
        return true;
    };
    only.iter().any(|requested| {
        let requested = requested.as_str();
        requested.is_empty()
            || kind.as_str() == requested
            || kind
                .as_str()
                .strip_prefix(requested)
                .is_some_and(|rest| rest.starts_with('.'))
    })
}

/// Two LSP ranges touch or overlap. Inclusive at the edges: a cursor sitting
/// at the start of a diagnostic still selects it.
fn ranges_overlap(a: &Range, b: &Range) -> bool {
    a.start <= b.end && b.start <= a.end
}

fn workspace_edit(uri: &Uri, edits: Vec<TextEdit>) -> WorkspaceEdit {
    WorkspaceEdit {
        changes: Some(HashMap::from([(uri.clone(), edits)])),
        ..Default::default()
    }
}

/// Word (ASCII identifier run) under an LSP position, with its byte span.
///
/// The position is UTF-16 based, so it must be converted to a byte offset
/// first: treating `position.character` as a byte index panics on lines
/// with non-ASCII text before the cursor (e.g. `café`). A position past
/// the last line yields `None`.
fn word_span_at(text: &str, position: Position) -> Option<(String, usize, usize)> {
    let index = LineIndex::new(text);
    let byte = index.position_to_byte(text, position)?;
    let bytes = text.as_bytes();
    let mut start = byte;
    let mut end = byte;
    while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
        start -= 1;
    }
    while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
        end += 1;
    }
    Some((text.get(start..end).unwrap_or("").to_string(), start, end))
}

fn word_at(text: &str, position: Position) -> String {
    word_span_at(text, position)
        .map(|(word, _, _)| word)
        .unwrap_or_default()
}

/// Whole-word occurrences of `word` as byte spans.
fn occurrence_spans(text: &str, word: &str) -> Vec<(usize, usize)> {
    if word.is_empty() {
        return Vec::new();
    }
    text.match_indices(word)
        .filter(|(offset, _)| {
            let before = text[..*offset].chars().next_back();
            let after = text[*offset + word.len()..].chars().next();
            before.is_none_or(|c| !c.is_alphanumeric() && c != '_')
                && after.is_none_or(|c| !c.is_alphanumeric() && c != '_')
        })
        .map(|(offset, found)| (offset, offset + found.len()))
        .collect()
}

/// Spans of comments and string/char literal tokens (see the module docs:
/// best-effort exclusion).
fn ignored_spans(text: &str) -> Vec<Span> {
    use compiler::lexer::Token;
    let mut sink = compiler::diagnostics::DiagnosticSink::new();
    let tokens = compiler::lexer::lex(text, &mut sink);
    tokens
        .into_iter()
        .filter(|token| {
            matches!(
                token.node,
                Token::LineComment(_)
                    | Token::BlockComment(_)
                    | Token::DocComment(_)
                    | Token::ModDocComment(_)
                    | Token::StringLit(_)
                    | Token::CharLit(_)
                    | Token::InterpStart(_)
                    | Token::InterpMiddle(_)
                    | Token::InterpEnd(_)
            )
        })
        .map(|token| token.span)
        .collect()
}

/// Whole-word ranges of `word`, excluding hits inside comments/strings and
/// inside `excluded` (declaration name spans).
fn reference_ranges(text: &str, word: &str, excluded: &[Span]) -> Vec<Range> {
    let mut ignored = ignored_spans(text);
    ignored.extend_from_slice(excluded);
    occurrence_spans(text, word)
        .into_iter()
        .filter(|(start, _)| {
            !ignored
                .iter()
                .any(|span| span.start <= *start && *start < span.end)
        })
        .map(|(start, end)| Range::new(position_at(text, start), position_at(text, end)))
        .collect()
}

/// Declaration occurrences of the resolved symbols in `path`: the whole-word
/// occurrence of the symbol's name inside its declaration span.
fn declaration_spans(
    definitions: &[noct_index::Symbol],
    path: &std::path::Path,
    text: &str,
) -> Vec<Span> {
    definitions
        .iter()
        .filter(|symbol| symbol.path == path)
        .filter(|symbol| {
            !symbol.name.is_empty() && symbol.name.chars().all(|c| c.is_alphanumeric() || c == '_')
        })
        .map(|symbol| compiler::analysis::name_span_in(text, &symbol.span, &symbol.name))
        .collect()
}

/// The same-document rename edit for a local binding.
fn single_file_edit(uri: &Uri, text: &str, word: &str, new_name: &str) -> WorkspaceEdit {
    let edits = occurrences(text, word)
        .into_iter()
        .map(|range| TextEdit {
            range,
            new_text: new_name.to_string(),
        })
        .collect();
    WorkspaceEdit {
        changes: Some(HashMap::from([(uri.clone(), edits)])),
        ..Default::default()
    }
}

fn occurrences(text: &str, word: &str) -> Vec<Range> {
    occurrence_spans(text, word)
        .into_iter()
        .map(|(start, end)| Range::new(position_at(text, start), position_at(text, end)))
        .collect()
}

/// Byte offset → LSP position (UTF-16 code units, not bytes/chars).
fn position_at(text: &str, offset: usize) -> Position {
    LineIndex::new(text).byte_to_position(text, offset)
}

fn full_range(text: &str) -> Range {
    LineIndex::new(text).byte_range_to_range(text, 0, text.len())
}

/// The single smallest edit turning `text` into `formatted`: the common byte
/// prefix and suffix are trimmed, then both split points are moved back to
/// char boundaries so the slices are always valid UTF-8.
fn minimal_edit(text: &str, formatted: &str) -> TextEdit {
    let mut prefix = text
        .bytes()
        .zip(formatted.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while prefix > 0 && !text.is_char_boundary(prefix) {
        prefix -= 1;
    }

    let mut suffix = text[prefix..]
        .bytes()
        .rev()
        .zip(formatted[prefix..].bytes().rev())
        .take_while(|(a, b)| a == b)
        .count();
    suffix = suffix
        .min(text.len() - prefix)
        .min(formatted.len() - prefix);
    while suffix > 0
        && (!text.is_char_boundary(text.len() - suffix)
            || !formatted.is_char_boundary(formatted.len() - suffix))
    {
        suffix -= 1;
    }

    let old_end = text.len() - suffix;
    let new_end = formatted.len() - suffix;
    TextEdit {
        range: LineIndex::new(text).byte_range_to_range(text, prefix, old_end),
        new_text: formatted[prefix..new_end].to_string(),
    }
}

/// `inner` lies fully inside `outer` (LSP positions order lexicographically).
fn range_contains(outer: &Range, inner: &Range) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

/// One level of indentation for on-type formatting: the canonical Noctivue
/// indent. The client's `options` (tab size / spaces) is deliberately
/// ignored so the result is deterministic and matches `noct fmt`.
const ON_TYPE_INDENT: &str = "    ";

/// Content of `line` without its terminator (`""` past the end).
fn line_content<'a>(text: &'a str, index: &LineIndex, line: usize) -> &'a str {
    match (index.line_start(line), index.line_content_end(text, line)) {
        (Some(start), Some(end)) => &text[start..end],
        _ => "",
    }
}

/// Leading spaces/tabs of one line.
fn leading_whitespace(line: &str) -> &str {
    let end = line
        .char_indices()
        .find(|(_, c)| !matches!(c, ' ' | '\t'))
        .map(|(i, _)| i)
        .unwrap_or(line.len());
    &line[..end]
}

/// The closest non-blank line above `line`, if any.
fn previous_non_blank(text: &str, index: &LineIndex, line: usize) -> Option<usize> {
    let mut current = line.checked_sub(1)?;
    loop {
        if !line_content(text, index, current).trim().is_empty() {
            return Some(current);
        }
        current = current.checked_sub(1)?;
    }
}

/// On-type edits for `ch` at `position` (see the module docs for the exact
/// rules). Only the leading whitespace of one line is ever replaced.
fn on_type_edits(text: &str, position: Position, ch: &str) -> Option<Vec<TextEdit>> {
    let index = LineIndex::new(text);
    let line = position.line as usize;
    if index.line_start(line).is_none() {
        return None;
    }
    let current = line_content(text, &index, line);
    let current_indent = leading_whitespace(current);
    let desired: String = match ch {
        "\n" => match previous_non_blank(text, &index, line) {
            Some(previous) => {
                let previous_line = line_content(text, &index, previous);
                let previous_indent = leading_whitespace(previous_line);
                if previous_line.trim_end().ends_with(':') {
                    format!("{previous_indent}{ON_TYPE_INDENT}")
                } else {
                    previous_indent.to_string()
                }
            }
            None => String::new(),
        },
        "}" => {
            // Only a line that actually starts with the closing brace.
            if !current.trim_start().starts_with('}') {
                return None;
            }
            let current_len = crate::text::utf16_len(current_indent);
            let mut opener_indent = "";
            let mut above = line.checked_sub(1);
            while let Some(candidate) = above {
                let content = line_content(text, &index, candidate);
                let trimmed = content.trim();
                if !trimmed.is_empty() {
                    let indent = leading_whitespace(content);
                    if trimmed.ends_with(':') && crate::text::utf16_len(indent) <= current_len {
                        opener_indent = indent;
                        break;
                    }
                }
                above = candidate.checked_sub(1);
            }
            opener_indent.to_string()
        }
        _ => return None,
    };
    if desired == current_indent {
        return None;
    }
    Some(vec![TextEdit {
        range: Range::new(
            Position::new(line as u32, 0),
            Position::new(line as u32, crate::text::utf16_len(current_indent)),
        ),
        new_text: desired,
    }])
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
