//! Canonical token metadata: the single keyword and operator tables that every
//! tool needing the language's vocabulary reads.
//!
//! Consumers: the TextMate grammar generator
//! (`compiler/src/tools/gen_syntax_highlighting.rs`), and - as the toolchain is
//! rebuilt - hover cards, completion and the LSP semantic-token legend.
//!
//! This module is a *view* of the language, not a second definition: the unit
//! tests at the bottom lex every entry through the real lexer, so the table
//! cannot silently drift from `keyword_or_ident` or the operator scanner.

use super::token::Token;

/// The syntax category used by language tooling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeywordGroup {
    /// Section 7.1 core keywords.
    Core,
    /// Section 7.2 type/system keywords.
    Type,
    /// Section 7.3 memory/concurrency keywords.
    Memory,
    /// Section 7.4 reserved-for-future-use keywords.
    Reserved,
    /// Recognized only so the parser can diagnose removed source forms.
    Legacy,
    /// Literal words (`true`, `false`) - lexed as `BoolLit`, not keywords.
    Literal,
}

/// One keyword entry: its spelling and its spec group.
pub struct Keyword {
    /// The exact source spelling.
    pub text: &'static str,
    /// The category that drives scopes and language completion.
    pub group: KeywordGroup,
}

impl Keyword {
    /// The TextMate scope this keyword is highlighted with.
    pub fn textmate_scope(&self) -> &'static str {
        match self.group {
            KeywordGroup::Core => "keyword.control.noctivue",
            KeywordGroup::Type if self.text == "derive" => {
                "keyword.declaration.function.pure.noctivue"
            }
            KeywordGroup::Type => "keyword.other.noctivue",
            KeywordGroup::Memory => "keyword.other.memory.noctivue",
            KeywordGroup::Reserved => "keyword.other.reserved.noctivue",
            KeywordGroup::Legacy => "invalid.illegal.legacy.noctivue",
            KeywordGroup::Literal => "constant.language.noctivue",
        }
    }
}

/// One parser-contextual syntax role. These spellings remain identifiers in
/// the lexer and are recognized by the parser only in their documented roles.
pub struct ContextualForm {
    /// The exact source spelling.
    pub text: &'static str,
    /// The TextMate scope used to distinguish role words from identifiers.
    pub textmate_scope: &'static str,
}

const CONTEXTUAL_FORMS: &[ContextualForm] = &[
    ContextualForm { text: "alias", textmate_scope: "keyword.declaration.alias.noctivue" },
    ContextualForm { text: "archetype", textmate_scope: "keyword.declaration.type.product.noctivue" },
    ContextualForm { text: "contract", textmate_scope: "keyword.declaration.contract.noctivue" },
    ContextualForm { text: "extend", textmate_scope: "keyword.declaration.extension.noctivue" },
    ContextualForm { text: "ffi", textmate_scope: "keyword.declaration.ffi.noctivue" },
    ContextualForm { text: "layout", textmate_scope: "keyword.modifier.layout.noctivue" },
    ContextualForm { text: "otherwise", textmate_scope: "keyword.control.otherwise.noctivue" },
    ContextualForm { text: "private", textmate_scope: "keyword.modifier.visibility.noctivue" },
    ContextualForm { text: "route", textmate_scope: "keyword.control.route.noctivue" },
    ContextualForm { text: "shift", textmate_scope: "keyword.declaration.function.effect.noctivue" },
    ContextualForm { text: "state", textmate_scope: "keyword.declaration.type.sum.noctivue" },
    ContextualForm { text: "task_group", textmate_scope: "keyword.control.concurrent.noctivue" },
];

/// Contextual language forms; unlike [`keywords`], these are not lexer
/// keywords and remain valid identifiers outside their syntactic roles.
pub fn contextual_forms() -> &'static [ContextualForm] {
    CONTEXTUAL_FORMS
}

/// Every word token recognized by the lexer. Removed spellings remain grouped
/// separately so diagnostics can identify them without presenting them as
/// valid syntax to completion or editor highlighting.
const KEYWORD_TABLE: &[Keyword] = &[
    // 7.1 Core keywords.
    Keyword { text: "as", group: KeywordGroup::Core },
    Keyword { text: "async", group: KeywordGroup::Core },
    Keyword { text: "await", group: KeywordGroup::Core },
    Keyword { text: "break", group: KeywordGroup::Core },
    Keyword { text: "const", group: KeywordGroup::Core },
    Keyword { text: "continue", group: KeywordGroup::Core },
    Keyword { text: "else", group: KeywordGroup::Core },
    Keyword { text: "for", group: KeywordGroup::Core },
    Keyword { text: "if", group: KeywordGroup::Core },
    Keyword { text: "import", group: KeywordGroup::Core },
    Keyword { text: "in", group: KeywordGroup::Core },
    Keyword { text: "let", group: KeywordGroup::Core },
    Keyword { text: "loop", group: KeywordGroup::Core },
    Keyword { text: "mod", group: KeywordGroup::Core },
    Keyword { text: "null", group: KeywordGroup::Core },
    Keyword { text: "return", group: KeywordGroup::Core },
    Keyword { text: "spawn", group: KeywordGroup::Core },
    Keyword { text: "use", group: KeywordGroup::Core },
    Keyword { text: "var", group: KeywordGroup::Core },
    Keyword { text: "while", group: KeywordGroup::Core },
    // 7.2 Type/system keywords.
    Keyword { text: "derive", group: KeywordGroup::Type },
    Keyword { text: "type", group: KeywordGroup::Type },
    Keyword { text: "unsafe", group: KeywordGroup::Type },
    // 7.3 Memory/concurrency keywords.
    Keyword { text: "owned", group: KeywordGroup::Memory },
    Keyword { text: "borrow", group: KeywordGroup::Memory },
    Keyword { text: "managed", group: KeywordGroup::Memory },
    Keyword { text: "weak", group: KeywordGroup::Memory },
    Keyword { text: "unowned", group: KeywordGroup::Memory },
    // 7.4 Reserved-for-future-use keywords.
    Keyword { text: "actor", group: KeywordGroup::Reserved },
    Keyword { text: "defer", group: KeywordGroup::Reserved },
    Keyword { text: "macro", group: KeywordGroup::Reserved },
    Keyword { text: "native", group: KeywordGroup::Reserved },
    Keyword { text: "operator", group: KeywordGroup::Reserved },
    Keyword { text: "protocol", group: KeywordGroup::Reserved },
    Keyword { text: "reflect", group: KeywordGroup::Reserved },
    Keyword { text: "static", group: KeywordGroup::Reserved },
    Keyword { text: "where", group: KeywordGroup::Reserved },
    Keyword { text: "yield", group: KeywordGroup::Reserved },
    // Removed syntax words stay tokenized for focused parser migration errors.
    Keyword { text: "enum", group: KeywordGroup::Legacy },
    Keyword { text: "export", group: KeywordGroup::Legacy },
    Keyword { text: "extern", group: KeywordGroup::Legacy },
    Keyword { text: "fn", group: KeywordGroup::Legacy },
    Keyword { text: "impl", group: KeywordGroup::Legacy },
    Keyword { text: "match", group: KeywordGroup::Legacy },
    Keyword { text: "struct", group: KeywordGroup::Legacy },
    Keyword { text: "task", group: KeywordGroup::Legacy },
    Keyword { text: "trait", group: KeywordGroup::Legacy },
    // Boolean literal words (lexed as BoolLit).
    Keyword { text: "true", group: KeywordGroup::Literal },
    Keyword { text: "false", group: KeywordGroup::Literal },
];

/// The keyword table.
pub fn keywords() -> &'static [Keyword] {
    KEYWORD_TABLE
}

/// Operators and punctuation, **longest first**.
///
/// TextMate tries patterns in order at each position, so a shorter entry
/// before a longer one would split `...` into `..` + `.`. The ordering
/// invariant is enforced by `operators_are_longest_first`.
pub const OPERATOR_TABLE: &[&str] = &[
    // Three-character operators.
    "..=", "...",
    // Two-character operators.
    "==", "!=", "<=", ">=", "<<", ">>", "&&", "||", "+=", "-=", "*=", "/=", "%=", "..", "??",
    "<-", "|>", "=>", "->", "::",
    // One-character operators and punctuation.
    "+", "-", "*", "/", "%", "<", ">", "!", "=", "?", ".", ":", ",", ";", "|", "(", ")", "[", "]",
    "{", "}", "&", "^", "~", "@", "#", "\\",
];

/// The operator table, longest first.
pub fn operators() -> &'static [&'static str] {
    OPERATOR_TABLE
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::DiagnosticSink;
    use crate::lexer::lex;

    /// Lex `text` and return the first token's kind and byte length.
    fn first_token(text: &str) -> (Token, usize) {
        let mut sink = DiagnosticSink::new();
        let tokens = lex(text, &mut sink);
        assert!(
            !sink.has_errors(),
            "lexing {text:?} produced errors: {:?}",
            sink.diagnostics()
        );
        let first = tokens.first().expect("lexer always emits at least EOF");
        (first.node.clone(), first.span.end - first.span.start)
    }

    #[test]
    fn every_keyword_is_recognised_by_the_lexer() {
        for kw in keywords() {
            let (token, len) = first_token(kw.text);
            assert!(
                !matches!(token, Token::Ident(_) | Token::Eof),
                "keyword {:?} lexed as {token:?}",
                kw.text
            );
            assert_eq!(
                len,
                kw.text.len(),
                "keyword {:?} not fully consumed",
                kw.text
            );
        }
    }

    #[test]
    fn removed_syntax_words_are_marked_legacy() {
        for spelling in [
            "enum", "export", "extern", "fn", "impl", "match", "struct", "task", "trait",
        ] {
            let keyword = keywords()
                .iter()
                .find(|keyword| keyword.text == spelling)
                .expect("legacy spelling remains lexed for diagnostics");
            assert_eq!(keyword.group, KeywordGroup::Legacy, "{spelling}");
            assert_eq!(
                keyword.textmate_scope(),
                "invalid.illegal.legacy.noctivue",
                "{spelling}"
            );
        }

        #[test]
        fn redesigned_words_have_role_specific_scopes() {
            let expected = [
                ("alias", "keyword.declaration.alias.noctivue"),
                ("archetype", "keyword.declaration.type.product.noctivue"),
                ("contract", "keyword.declaration.contract.noctivue"),
                ("extend", "keyword.declaration.extension.noctivue"),
                ("ffi", "keyword.declaration.ffi.noctivue"),
                ("layout", "keyword.modifier.layout.noctivue"),
                ("otherwise", "keyword.control.otherwise.noctivue"),
                ("private", "keyword.modifier.visibility.noctivue"),
                ("route", "keyword.control.route.noctivue"),
                ("shift", "keyword.declaration.function.effect.noctivue"),
                ("state", "keyword.declaration.type.sum.noctivue"),
                ("task_group", "keyword.control.concurrent.noctivue"),
            ];
            for (text, scope) in expected {
                let form = contextual_forms()
                    .iter()
                    .find(|form| form.text == text)
                    .expect("redesigned contextual spelling");
                assert_eq!(form.textmate_scope, scope, "{text}");
            }

            let derive = keywords()
                .iter()
                .find(|keyword| keyword.text == "derive")
                .expect("derive keyword");
            assert_eq!(
                derive.textmate_scope(),
                "keyword.declaration.function.pure.noctivue"
            );
        }
    }

    #[test]
    fn contextual_forms_remain_identifiers() {
        for form in contextual_forms() {
            let (token, len) = first_token(form.text);
            assert_eq!(
                token,
                Token::Ident(form.text.to_string()),
                "contextual spelling {:?} must remain an identifier",
                form.text
            );
            assert_eq!(len, form.text.len());
        }
    }

    #[test]
    fn every_operator_is_consumed_as_one_token() {
        for op in operators() {
            let (_, len) = first_token(op);
            assert_eq!(len, op.len(), "operator {op:?} was not consumed whole");
        }
    }

    #[test]
    fn operators_are_longest_first() {
        for (i, earlier) in OPERATOR_TABLE.iter().enumerate() {
            for later in OPERATOR_TABLE.iter().skip(i + 1) {
                assert!(
                    !later.starts_with(earlier),
                    "{later:?} must come before its prefix {earlier:?}"
                );
            }
        }
    }

    #[test]
    fn tables_have_no_duplicates() {
        let mut seen = Vec::new();
        for op in OPERATOR_TABLE {
            assert!(!seen.contains(op), "duplicate operator {op:?}");
            seen.push(*op);
        }
        let mut seen = Vec::new();
        for kw in KEYWORD_TABLE {
            assert!(!seen.contains(&kw.text), "duplicate keyword {:?}", kw.text);
            seen.push(kw.text);
        }
    }
}
