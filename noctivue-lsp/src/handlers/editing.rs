//! Editing requests: references, rename, formatting (full/range/on-type),
//! document highlight and code actions.
//!
//! Boundary: text-range operations on the open document. References and
//! rename are deliberately same-file word matches for now (cross-file goes
//! through the index in a later slice). `.nv` formatting is the real `noct-fmt`
//! v2 AST printer (never partial: a refusal answers `null`); nestpkg files
//! keep their canonical `serialize_*` formatting. Every position/range
//! conversion goes through `text::LineIndex` (UTF-16).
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

use std::collections::HashMap;

use lsp_server::Request;
use lsp_types::*;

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
