//! Parser — token stream → unresolved AST.
//!
//! Responsibilities (COMPILER_ARCHITECTURE.md §3):
//! - Implement the formal EBNF grammar from SYNTAX.md §10.
//! - Produce [`crate::ast`] nodes.
//! - **Zero semantic reasoning**: declarations are recognized by their
//!   explicit role keywords; the parser does not infer declaration kinds.
//!
//! The parser is a hand-written recursive-descent parser. No PEG or parser-
//! combinator library is used, per COMPILER_ARCHITECTURE.md §4.

pub mod grammar;

#[cfg(test)]
mod tests;

use crate::ast::Program;
use crate::diagnostics::DiagnosticSink;
use crate::lexer::Spanned;
use crate::lexer::Token;

/// Parse a token stream into an unresolved [`Program`] AST.
///
/// Errors are emitted into `sink`. The returned `Program` may be partially
/// constructed if errors were encountered (best-effort error recovery).
///
/// Comments are whitespace as far as the grammar is concerned: they are
/// stripped at this boundary so no structural position can choke on one
/// (previously: stray E0108/E0105/E0106 inside enum bodies and match
/// arms whenever a comment sat there — exposed by the v2 formatter's
/// trailing-comment placement). Spans of surviving tokens are untouched;
/// the lexer still emits comments, so LSP, doc, lint, and fmt keep
/// their own comment views. (`skip_trivia` inside the grammar stays as
/// a second layer for the top-level loop.)
pub fn parse(tokens: &[Spanned<Token>], sink: &mut DiagnosticSink) -> Program {
    let code: Vec<Spanned<Token>> = tokens
        .iter()
        .filter(|t| {
            !matches!(
                t.node,
                Token::LineComment(_)
                    | Token::BlockComment(_)
                    | Token::DocComment(_)
                    | Token::ModDocComment(_)
            )
        })
        .cloned()
        .collect();
    let mut p = grammar::Parser::new(&code, sink);
    p.parse_program()
}
