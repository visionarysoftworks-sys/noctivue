//! Semantic-token requests (full, delta and range).
//!
//! Boundary: lexes the document with the real compiler frontend and encodes
//! the tokens in the LSP delta format. Every column/length is UTF-16 code
//! units via `text::LineIndex`; token kinds come from the compiler lexer, so
//! highlighting cannot drift from the language.
//!
//! # Delta
//!
//! `textDocument/semanticTokens/full` answers carry a `resultId` naming that
//! exact token array (document version + content hash). The last array per
//! document is cached in [`Shared`]; `…/full/delta` diffs the current array
//! against the cached one when `previousResultId` matches it (prefix/suffix
//! trim → one `SemanticTokensEdit`, offsets in the flattened 5-u32-per-token
//! stream) and answers a full result otherwise. Ids are per-document (the
//! cache is keyed by URI) and version-aware (a stale id never matches text
//! from another version).

use lsp_server::Request;
use lsp_types::*;

use crate::nestpkg;
use crate::text::LineIndex;
use crate::worker::RequestContext;

impl RequestContext {
    pub(crate) fn handle_semantic_tokens(&mut self, req: Request) {
        let params: SemanticTokensParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid semantic token params: {error}"));
                return;
            }
        };
        let uri = params.text_document.uri;
        // nestpkg coloring comes from the TextMate grammar; the `.nv`
        // lexer would mis-tokenize manifest text, so return empty.
        if nestpkg::is_nestpkg_uri(&uri) {
            self.send_value(req.id, empty_tokens());
            return;
        }
        let Some(snapshot) = self.document_snapshot(&uri) else {
            self.send_value(req.id, empty_tokens());
            return;
        };
        let data = semantic_tokens(&snapshot.text);
        let result_id = result_id_for(snapshot.version, &data);
        // This array becomes the base of the next delta request.
        self.shared
            .store_semantic_tokens(uri, result_id.clone(), data.clone());
        let result = SemanticTokensResult::Tokens(SemanticTokens {
            result_id: Some(result_id),
            data,
        });
        self.send_value(req.id, result);
    }

    pub(crate) fn handle_semantic_tokens_delta(&mut self, req: Request) {
        let params: SemanticTokensDeltaParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(
                    req.id,
                    format!("Invalid semantic token delta params: {error}"),
                );
                return;
            }
        };
        let uri = params.text_document.uri;
        let previous_result_id = params.previous_result_id;
        if nestpkg::is_nestpkg_uri(&uri) {
            self.send_value(
                req.id,
                SemanticTokensFullDeltaResult::Tokens(empty_semantic_tokens()),
            );
            return;
        }
        let Some(snapshot) = self.document_snapshot(&uri) else {
            self.send_value(
                req.id,
                SemanticTokensFullDeltaResult::Tokens(empty_semantic_tokens()),
            );
            return;
        };
        let data = semantic_tokens(&snapshot.text);
        let result_id = result_id_for(snapshot.version, &data);
        // Read the base BEFORE replacing the cache with this result.
        let previous = self
            .shared
            .cached_semantic_tokens(&uri, &previous_result_id);
        self.shared
            .store_semantic_tokens(uri, result_id.clone(), data.clone());
        let result = match previous {
            Some(previous) => SemanticTokensFullDeltaResult::TokensDelta(SemanticTokensDelta {
                result_id: Some(result_id),
                edits: delta_edits(&previous, &data),
            }),
            // Unknown/stale base: a full result is always a valid answer.
            None => SemanticTokensFullDeltaResult::Tokens(SemanticTokens {
                result_id: Some(result_id),
                data,
            }),
        };
        self.send_value(req.id, result);
    }

    pub(crate) fn handle_semantic_tokens_range(&mut self, req: Request) {
        let params: SemanticTokensRangeParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(
                    req.id,
                    format!("Invalid semantic token range params: {error}"),
                );
                return;
            }
        };
        let uri = params.text_document.uri;
        if nestpkg::is_nestpkg_uri(&uri) {
            let result = SemanticTokensRangeResult::Tokens(SemanticTokens {
                result_id: None,
                data: Vec::new(),
            });
            self.send_value(req.id, result);
            return;
        }
        let range = params.range;
        let data = self
            .text_at(&uri)
            .map(|text| semantic_tokens_in_range(&text, range))
            .unwrap_or_default();
        let result = SemanticTokensRangeResult::Tokens(SemanticTokens {
            result_id: None,
            data,
        });
        self.send_value(req.id, result);
    }
}

struct AbsoluteToken {
    line: u32,
    start: u32,
    length: u32,
    token_type: u32,
    modifiers: u32,
}

fn absolute_tokens(text: &str) -> Vec<AbsoluteToken> {
    use compiler::lexer::Token;

    // Lex with the real compiler frontend so token boundaries and kinds are
    // exact. Anything the lexer cannot classify (operators, punctuation) is
    // deliberately left without a semantic token so the TextMate grammar
    // keeps painting it.
    let mut sink = compiler::diagnostics::DiagnosticSink::new();
    let spanned = compiler::lexer::lex(text, &mut sink);

    // Line start byte offsets (LF/CRLF aware) for UTF-16 conversion below.
    let index = LineIndex::new(text);

    let mut tokens = Vec::new();
    for st in &spanned {
        let mut modifiers = 0u32;
        let token_type = match &st.node {
            Token::Indent | Token::Dedent | Token::Newline | Token::Eof => continue,
            // Core (§7.1) keywords render as `keyword` (legend index 4).
            // Type/system (§7.2), reserved (§7.4) and boolean literals fall
            // through to the TextMate grammar so their finer scopes
            // (`keyword.other`, `keyword.other.reserved`, `constant.language`)
            // keep distinct theme colors. Memory/concurrency keywords use
            // `modifier` (index 10).
            Token::As
            | Token::Async
            | Token::Await
            | Token::Break
            | Token::Const
            | Token::Continue
            | Token::Else
            | Token::For
            | Token::If
            | Token::Import
            | Token::In
            | Token::Let
            | Token::Loop
            | Token::Mod
            | Token::Null
            | Token::Return
            | Token::Spawn
            | Token::Use
            | Token::Var
            | Token::While => 4,
            Token::Owned
            | Token::Borrow
            | Token::Managed
            | Token::Weak
            | Token::Unowned => 10,
            Token::Derive
            | Token::Enum
            | Token::Fn
            | Token::Impl
            | Token::Struct
            | Token::Trait
            | Token::Type
            | Token::Unsafe
            | Token::Actor
            | Token::Defer
            | Token::Extern
            | Token::Macro
            | Token::Native
            | Token::Operator
            | Token::Protocol
            | Token::Reflect
            | Token::Static
            | Token::Task
            | Token::Where
            | Token::Yield
            | Token::Export
            | Token::Match
            | Token::True
            | Token::False
            | Token::BoolLit(_) => continue,
            Token::Ident(name) => {
                let contextual_type = compiler::lexer::meta::contextual_forms()
                    .iter()
                    .find_map(|form| {
                        if form.text != name {
                            return None;
                        }
                        if form.textmate_scope.starts_with("keyword.declaration.") {
                            Some(11)
                        } else if form.textmate_scope.starts_with("keyword.control.") {
                            Some(4)
                        } else if form.textmate_scope.starts_with("keyword.modifier.") {
                            Some(10)
                        } else {
                            None
                        }
                    });
                if let Some(token_type) = contextual_type {
                    token_type
                } else {
                    let is_type = name.chars().next().is_some_and(|c| c.is_uppercase());
                    // Function when the identifier is applied: the next non-blank
                    // character on the same line is `(`. Covers both definitions
                    // (`fn add(`) and calls (`println(`/ `obj.method(`).
                    let is_call = !is_type
                        && text
                            .get(st.span.end.min(text.len())..)
                            .and_then(|rest| {
                                rest.chars().find(|c| !matches!(c, ' ' | '\t'))
                            })
                            == Some('(');
                    let previous = text.as_bytes()[..st.span.start.min(text.len())]
                        .iter()
                        .rev()
                        .copied()
                        .find(|byte| !byte.is_ascii_whitespace());
                    if previous == Some(b'@') {
                        0 // namespace: the package name after `@`
                    } else if is_type {
                        1
                    } else if previous == Some(b'.') {
                        if is_call {
                            8 // method call after a receiver
                        } else {
                            9 // property / field access
                        }
                    } else if is_call {
                        2
                    } else {
                        3
                    }
                }
            }
            Token::IntLit(_) | Token::FloatLit(_) => 6,
            Token::CharLit(_)
            | Token::StringLit(_)
            | Token::InterpStart(_)
            | Token::InterpMiddle(_)
            | Token::InterpEnd(_) => 5,
            Token::LineComment(_) | Token::BlockComment(_) => 7,
            Token::DocComment(_) | Token::ModDocComment(_) => {
                modifiers = 1; // legend modifier bit 0: `documentation`
                7
            }
            // Operators & punctuation: no semantic token (TextMate paints them).
            _ => continue,
        };
        push_span_fragments(
            text,
            &index,
            st.span.start,
            st.span.end,
            token_type,
            modifiers,
            &mut tokens,
        );
    }
    tokens
}

/// Emit one [`AbsoluteToken`] per line covered by the byte range
/// `[start, end)`. Semantic tokens must not span lines, so block comments
/// and multi-line strings are split into per-line fragments.
///
/// `AbsoluteToken::start`/`length` are UTF-16 code units relative to the
/// line start, as the protocol requires; computing them in bytes drifts
/// highlighting after every non-ASCII character on the line.
fn push_span_fragments(
    text: &str,
    index: &LineIndex,
    start: usize,
    end: usize,
    token_type: u32,
    modifiers: u32,
    out: &mut Vec<AbsoluteToken>,
) {
    let start = start.min(text.len());
    let end = end.min(text.len()).max(start);
    if end == start {
        return;
    }
    let mut line = index.line_of(start);
    while let Some(line_start) = index.line_start(line) {
        if line_start >= end {
            break;
        }
        let Some(line_end) = index.line_content_end(text, line) else {
            break;
        };
        let seg_start = start.max(line_start);
        let seg_end = end.min(line_end);
        if seg_end > seg_start {
            let start_col = index.byte_to_position(text, seg_start).character;
            let end_col = index.byte_to_position(text, seg_end).character;
            out.push(AbsoluteToken {
                line: line as u32,
                start: start_col,
                length: end_col.saturating_sub(start_col),
                token_type,
                modifiers,
            });
        }
        line += 1;
    }
}

/// Encode absolute tokens as protocol deltas. `start`/`length` are already
/// UTF-16 code units from [`push_span_fragments`].
fn encode_tokens(absolute: &[AbsoluteToken]) -> Vec<SemanticToken> {
    let mut tokens = Vec::with_capacity(absolute.len());
    let mut previous_line = 0u32;
    let mut previous_start = 0u32;
    for (i, tok) in absolute.iter().enumerate() {
        let (delta_line, delta_start) = if i == 0 {
            (tok.line, tok.start)
        } else {
            let dl = tok.line - previous_line;
            let ds = if dl == 0 {
                tok.start - previous_start
            } else {
                tok.start
            };
            (dl, ds)
        };
        tokens.push(SemanticToken {
            delta_line,
            delta_start,
            length: tok.length,
            token_type: tok.token_type,
            token_modifiers_bitset: tok.modifiers,
        });
        previous_line = tok.line;
        previous_start = tok.start;
    }
    tokens
}

fn semantic_tokens(text: &str) -> Vec<SemanticToken> {
    encode_tokens(&absolute_tokens(text))
}

fn empty_semantic_tokens() -> SemanticTokens {
    SemanticTokens {
        result_id: None,
        data: Vec::new(),
    }
}

fn empty_tokens() -> SemanticTokensResult {
    SemanticTokensResult::Tokens(empty_semantic_tokens())
}

/// Result id naming one exact token array: the document version it was
/// computed from plus an FNV-1a hash of the encoded fields. Per-document by
/// construction (the cache is keyed by URI) and version-aware (a stale id
/// from another version hashes differently or carries another version).
fn result_id_for(version: i32, data: &[SemanticToken]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for token in data {
        for value in [
            token.delta_line,
            token.delta_start,
            token.length,
            token.token_type,
            token.token_modifiers_bitset,
        ] {
            for byte in value.to_le_bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    format!("v{version}-{hash:016x}")
}

/// One prefix/suffix edit turning `previous` into `current`. Offsets are in
/// the flattened stream (5 u32 per token), as the protocol requires.
fn delta_edits(previous: &[SemanticToken], current: &[SemanticToken]) -> Vec<SemanticTokensEdit> {
    let prefix = previous
        .iter()
        .zip(current.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let max_suffix = previous.len().min(current.len()).saturating_sub(prefix);
    let suffix = previous
        .iter()
        .rev()
        .zip(current.iter().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    let delete_count = previous.len() - prefix - suffix;
    let inserted: Vec<SemanticToken> = current[prefix..current.len() - suffix].to_vec();
    if delete_count == 0 && inserted.is_empty() {
        return Vec::new();
    }
    vec![SemanticTokensEdit {
        start: (prefix * 5) as u32,
        delete_count: (delete_count * 5) as u32,
        data: if inserted.is_empty() {
            None
        } else {
            Some(inserted)
        },
    }]
}

fn semantic_tokens_in_range(text: &str, range: Range) -> Vec<SemanticToken> {
    let all = absolute_tokens(text);
    let filtered: Vec<AbsoluteToken> = all
        .into_iter()
        .filter(|tok| {
            if tok.line < range.start.line || tok.line > range.end.line {
                return false;
            }
            if tok.line == range.start.line && tok.start + tok.length <= range.start.character {
                return false;
            }
            if tok.line == range.end.line && tok.start >= range.end.character {
                return false;
            }
            true
        })
        .collect();
    encode_tokens(&filtered)
}

#[cfg(test)]
mod utf16_tests {
    use super::*;

    #[test]
    fn semantic_token_columns_are_utf16_code_units() {
        let text = "fn f():\n    let s: String = \"😀\" // tail\n";
        let absolute = absolute_tokens(text);
        let Some(comment) = absolute.iter().find(|t| t.token_type == 7) else {
            panic!("no comment token");
        };
        let Some(line) = text.lines().nth(1) else {
            panic!("no second line");
        };
        let Some(comment_byte) = line.find("//") else {
            panic!("no comment marker");
        };
        // The emoji is 4 bytes but 2 UTF-16 units, so byte columns and
        // UTF-16 columns differ by 2 after it.
        assert_eq!(comment.line, 1);
        assert_eq!(comment.start, crate::text::utf16_len(&line[..comment_byte]));
        assert_eq!(
            comment.length,
            crate::text::utf16_len(&line[comment_byte..])
        );
    }

    #[test]
    fn semantic_tokens_distinguish_namespaces_members_and_memory_keywords() {
        let text = "import @ui\nderive foo(owned x: Int):\n    ui.canvas.draw(x)\n    let ok: true\n";
        let absolute = absolute_tokens(text);
        let token_at = |line: usize, needle: &str| -> Option<u32> {
            let line_text = text.lines().nth(line).expect("line");
            let byte = line_text.find(needle).expect("needle on line");
            let start = crate::text::utf16_len(&line_text[..byte]) as u32;
            let length = crate::text::utf16_len(needle) as u32;
            absolute
                .iter()
                .find(|tok| tok.line == line as u32 && tok.start == start && tok.length == length)
                .map(|tok| tok.token_type)
        };
        assert_eq!(token_at(0, "import"), Some(4));
        assert_eq!(token_at(0, "ui"), Some(0), "@ui is a namespace");
        assert_eq!(
            token_at(1, "derive"),
            None,
            "derive keeps the grammar's keyword.other scope"
        );
        assert_eq!(token_at(1, "foo"), Some(2), "function definition");
        assert_eq!(token_at(1, "owned"), Some(10), "memory keyword");
        assert_eq!(token_at(1, "Int"), Some(1));
        assert_eq!(token_at(2, "ui"), Some(3));
        assert_eq!(token_at(2, "canvas"), Some(9), "field access");
        assert_eq!(token_at(2, "draw"), Some(8), "method call");
        assert_eq!(token_at(2, "x"), Some(3));
        assert_eq!(
            token_at(3, "true"),
            None,
            "boolean literals keep the grammar's constant.language scope"
        );

        let comments = absolute_tokens("/// docs\n//! module\n// plain\n");
        let modifiers: Vec<(u32, u32)> = comments
            .iter()
            .map(|tok| (tok.token_type, tok.modifiers))
            .collect();
        assert_eq!(
            modifiers,
            vec![(7, 1), (7, 1), (7, 0)],
            "doc comments carry the documentation modifier"
        );
    }

    #[test]
    fn semantic_tokens_highlight_redesigned_contextual_forms() {
        let text = "archetype Widget:\ncontract Render:\nasync shift render():\n    task_group:\n        let job: spawn work()\n        await job\n    route true:\n        true: 1\n        otherwise: 0\n";
        let absolute = absolute_tokens(text);
        let token_at = |line: usize, needle: &str| -> Option<u32> {
            let line_text = text.lines().nth(line).expect("line");
            let byte = line_text.find(needle).expect("needle on line");
            let start = crate::text::utf16_len(&line_text[..byte]) as u32;
            let length = crate::text::utf16_len(needle) as u32;
            absolute
                .iter()
                .find(|token| {
                    token.line == line as u32 && token.start == start && token.length == length
                })
                .map(|token| token.token_type)
        };

        assert_eq!(token_at(0, "archetype"), Some(11));
        assert_eq!(token_at(1, "contract"), Some(11));
        assert_eq!(token_at(2, "shift"), Some(11));
        assert_eq!(token_at(3, "task_group"), Some(4));
        assert_eq!(token_at(4, "spawn"), Some(4));
        assert_eq!(token_at(6, "route"), Some(4));
        assert_eq!(token_at(8, "otherwise"), Some(4));

        let text = "private shift helper():\n    1\narchetype CPoint:\n    layout: C\n";
        let absolute = absolute_tokens(text);
        let token_at = |line: usize, needle: &str| -> Option<u32> {
            let line_text = text.lines().nth(line).expect("line");
            let byte = line_text.find(needle).expect("needle on line");
            let start = crate::text::utf16_len(&line_text[..byte]) as u32;
            let length = crate::text::utf16_len(needle) as u32;
            absolute
                .iter()
                .find(|token| {
                    token.line == line as u32 && token.start == start && token.length == length
                })
                .map(|token| token.token_type)
        };
        assert_eq!(token_at(0, "private"), Some(10));
        assert_eq!(token_at(3, "layout"), Some(10));

        let legacy = absolute_tokens("export match fn");
        assert!(
            legacy.is_empty(),
            "removed syntax words should defer to their invalid TextMate scopes"
        );
    }
}
