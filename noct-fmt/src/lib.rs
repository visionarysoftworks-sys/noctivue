//! `noct fmt` — AST printer (P-004 v2 scope; the DEFAULT formatter).
//!
//! Prints the PARSED program (pre-resolve) in expanded canonical form.
//! Pre-resolve is load-bearing for D6: concise (`User:`,
//! `calculate(x: Int) -> Int:`) and explicit (`struct`/`fn`) spellings
//! are distinct AST nodes (`BareDecl` vs `Function`), so printing each
//! as written never rewrites the author's choice. Statement-level
//! functions print bare with two load-bearing exceptions (empty
//! parameter lists drop their parens — `name():` would reparse as a
//! trailing-block call — and single-expression bodies keep `fn` —
//! bare `name: expr` would reparse as `Decl`); both were caught by
//! the equivalence gate, not by reasoning.
//!
//! Canonical form (D1/D2/D4/D5/D6):
//! - 4-space indents (D1); LF; exactly one `\n` at EOF; at most one
//!   blank line, and only between top-level items (D2).
//! - One statement per line; `;` is never emitted except by the
//!   density heuristic (D3 — the parser already drops `;`, so removal
//!   is automatic).
//! - Density heuristic: runs of tiny single-line statements (plain
//!   `let`/`var`/`state`/`assign`/`decl`/simple-expression, no attached
//!   comments) join with `; ` while the joined line stays within the
//!   100-column cap (D5). Anything else stays expanded (D4).
//! - Calls/lists/struct literals that fit print single-line; past the
//!   cap they break (one element per line, trailing commas) — SYNTAX
//!   §7 requires both directions.
//! - Expressions gain one-space operator padding; literals print in
//!   reparse-stable spellings (ints decimal, floats via `{:?}` so `1.0`
//!   never becomes `1`, strings/char re-escaped with exactly the
//!   escapes the lexer reads, `{`/`}` as `\{`/`\}`).
//! - Operator nesting parenthesizes by SYNTAX §9 precedence (a
//!   same-or-looser right child, a strictly looser left child, and any
//!   non-atom in operand/base/callee position) so the output always
//!   reparses to the same tree. `Variant()` keeps its parens (dropping
//!   them would turn a variant test into a binding — the L-001 trap).
//!
//! Comments: comment-only lines above a node attach leading (greedily —
//! blank lines never orphan a comment; association may shift but no
//! byte is ever lost); a comment trailing a node's last line attaches
//! trailing; `//!` file docs hoist to the header; leftovers flush at
//! EOF. Inline block comments inside code lines are REFUSED loud — v2
//! only handles what it provably preserves.
//!
//! Gates (all blocking, like v1): AST-equivalence (reparse the output
//! and compare structurally, spans ignored — skipped only when the
//! INPUT has parse errors, where recovery trees can legally wobble;
//! no-new-errors still applies there), idempotency, no-new-errors.

use std::collections::{HashMap, HashSet};

use compiler::ast::*;
use compiler::diagnostics::DiagnosticSink;
use compiler::lexer::{Spanned, Token};

/// Loud refusal (v2 prints nothing on these paths).
#[derive(Debug)]
pub struct Fmt2Error {
    pub message: String,
}

const LINE_CAP: usize = 100;
const INDENT: &str = "    ";

/// Format with the v2 AST printer, running all three gates.
pub fn format_v2(source: &str) -> Result<String, Fmt2Error> {
    check_no_tab_indent(source)?;
    let (program, tokens, in_errors) = parse_keep_tokens(source);
    // v2 reasons about structure, so it requires parseable input
    // (the `--v1` byte-level trivia mode stays available for the rest —
    // refusing here reports an input problem, never a formatter bug).
    if in_errors > 0 {
        return Err(Fmt2Error {
            message: format!(
                "cannot format: input has {in_errors} parse error(s); fix them or use --v1 trivia mode"
            ),
        });
    }
    let out = print_with_tokens(&program, &tokens, source)?;
    // Gate 1: AST-equivalence (input is clean by the check above, so
    // recovery wobble cannot excuse a mismatch).
    let (program2, _, out_errors) = parse_keep_tokens(&out);
    if !ast_eq_program(&program, &program2) {
        return Err(Fmt2Error {
            message: "formatter bug (v2 output parses to a different AST); output not written"
                .to_string(),
        });
    }
    // Gate 2: idempotency.
    let (program2b, tokens2, _) = parse_keep_tokens(&out);
    let out2 = print_with_tokens(&program2b, &tokens2, &out)?;
    if out2 != out {
        return Err(Fmt2Error {
            message: "formatter bug (v2 output is not idempotent); output not written".to_string(),
        });
    }
    // Gate 3: no-new-errors.
    if out_errors > in_errors {
        return Err(Fmt2Error {
            message: format!(
                "refusing to write: v2 output has more errors ({out_errors}) than input ({in_errors})"
            ),
        });
    }
    Ok(out)
}

/// D1: tabs in leading whitespace are a loud error, never silently
/// re-indented (same rule as v1 — v2 reprints all indentation, which
/// would otherwise launder tabs without a word). Span lines are
/// opaque; blank lines exempt (their whitespace dies as trailing).
fn check_no_tab_indent(source: &str) -> Result<(), Fmt2Error> {
    let mut in_triple = false;
    for (index, line) in source.replace("\r\n", "\n").split('\n').enumerate() {
        if in_triple {
            if line.matches("\"\"\"").count() % 2 == 1 {
                in_triple = false;
            }
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        // A `"""` opener ends code for this line (same conservatism as v1).
        let code = match line.find("\"\"\"") {
            Some(i) => &line[..i],
            None => line,
        };
        let indent_len = code.len() - code.trim_start_matches([' ', '\t']).len();
        if code[..indent_len].contains('\t') {
            return Err(Fmt2Error {
                message: format!(
                    "line {}: tab in leading whitespace (use 4 spaces per level)",
                    index + 1
                ),
            });
        }
        if line.matches("\"\"\"").count() % 2 == 1 {
            in_triple = true;
        }
    }
    Ok(())
}

fn parse_keep_tokens(source: &str) -> (Program, Vec<Spanned<Token>>, usize) {
    let mut sink = DiagnosticSink::new();
    let tokens = compiler::lexer::lex(source, &mut sink);
    let program = compiler::parser::parse(&tokens, &mut sink);
    let errors = sink.diagnostics().iter().filter(|d| d.is_error()).count();
    (program, tokens, errors)
}

fn print_with_tokens(
    program: &Program,
    tokens: &[Spanned<Token>],
    source: &str,
) -> Result<String, Fmt2Error> {
    let mut cx = Cx::build(source, tokens)?;
    let mut out = String::new();
    // `//!` file docs first, then a blank line when more follows.
    let mut first = true;
    for c in cx.take_moddocs() {
        out.push_str(&c);
        out.push('\n');
    }
    if !program.imports.is_empty() {
        if !first {
            out.push('\n');
        }
        let import_starts: Vec<usize> = program.imports.iter().map(|i| i.span.start).collect();
        let import_suffixes = cx.trailing_suffixes(&import_starts);
        for (import, suffix) in program.imports.iter().zip(import_suffixes) {
            // Imports carry leading comments like any node.
            for line in cx.leading_for(import.span.start) {
                out.push_str(&indent_lines(&line, 0));
                out.push('\n');
            }
            out.push_str(&print_import(import));
            out.push_str(&suffix);
            out.push('\n');
        }
        first = false;
    }
    let item_starts: Vec<usize> = program.items.iter().map(|i| item_span(i).start).collect();
    let item_suffixes = cx.trailing_suffixes(&item_starts);
    for (item, suffix) in program.items.iter().zip(item_suffixes) {
        if !first {
            out.push('\n');
        }
        first = false;
        for line in print_item(item, 0, &mut cx, &suffix) {
            out.push_str(&line);
            out.push('\n');
        }
    }
    // Orphaned trailing comments (after the last item) flush at EOF.
    for line in cx.flush_rest() {
        out.push_str(&line);
        out.push('\n');
    }
    if out.is_empty() {
        return Ok("\n".to_string());
    }
    Ok(out)
}

// ── Comment table ─────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum CommentKind {
    Line,
    Doc,
    ModDoc,
    Block,
}

struct Comment {
    start_line: usize,
    end_line: usize,
    start_off: usize,
    kind: CommentKind,
    text: String,
}

struct Cx<'a> {
    source: &'a str,
    line_starts: Vec<usize>,
    comments: Vec<Comment>,
    consumed: HashSet<usize>,
    no_semicolon_join: bool,
}

impl<'a> Cx<'a> {
    fn build(source: &'a str, tokens: &[Spanned<Token>]) -> Result<Self, Fmt2Error> {
        let mut line_starts = vec![0usize];
        for (i, b) in source.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        let line_of = |off: usize| -> usize {
            match line_starts.binary_search(&off.min(source.len())) {
                Ok(l) => l + 1,
                Err(l) => l,
            }
        };
        // Lines containing real code (anything but comments and the
        // structural trivia tokens), with code-token spans per line
        // (for the inline-block-comment rule below).
        let mut code_spans: HashMap<usize, Vec<(usize, usize)>> = HashMap::new();
        let mut comments = Vec::new();
        for tok in tokens {
            let is_trivia = matches!(
                tok.node,
                Token::Newline | Token::Indent | Token::Dedent | Token::Eof
            );
            let kinded: Option<(CommentKind, String)> = match &tok.node {
                Token::LineComment(t) => Some((CommentKind::Line, t.clone())),
                Token::DocComment(t) => Some((CommentKind::Doc, t.clone())),
                Token::ModDocComment(t) => Some((CommentKind::ModDoc, t.clone())),
                Token::BlockComment(t) => Some((CommentKind::Block, t.clone())),
                _ => None,
            };
            if let Some((kind, text)) = kinded {
                let start_line = line_of(tok.span.start);
                let end_line = line_of(tok.span.end.min(source.len()));
                comments.push(Comment {
                    start_line,
                    end_line,
                    start_off: tok.span.start,
                    kind,
                    text,
                });
            } else if !is_trivia {
                let (mut l0, mut l1) = (
                    line_of(tok.span.start),
                    line_of(tok.span.end.min(source.len())),
                );
                if l1 < l0 {
                    std::mem::swap(&mut l0, &mut l1);
                }
                for l in l0..=l1 {
                    code_spans
                        .entry(l)
                        .or_default()
                        .push((tok.span.start, tok.span.end));
                }
            }
        }
        // Inline block comments inside code lines are refused:
        // attachment cannot place them without moving bytes.
        for c in &comments {
            if c.kind != CommentKind::Block {
                continue;
            }
            if block_comment_is_inline(c, &code_spans) {
                return Err(Fmt2Error {
                    message: format!(
                        "inline block comment on line {} (v2 keeps comments only on their own lines or trailing); split it out",
                        c.start_line
                    ),
                });
            }
        }
        Ok(Cx {
            source,
            line_starts,
            comments,
            consumed: HashSet::new(),
            no_semicolon_join: false,
        })
    }

    fn line_of(&self, off: usize) -> usize {
        match self.line_starts.binary_search(&off.min(self.source.len())) {
            Ok(l) => l + 1,
            Err(l) => l,
        }
    }

    fn indent_level_at(&self, off: usize) -> usize {
        let line = self.line_of(off).saturating_sub(1);
        let start = self.line_starts.get(line).copied().unwrap_or(0);
        self.source[start..off.min(self.source.len())]
            .chars()
            .take_while(|ch| *ch == ' ')
            .count()
            / INDENT.len()
    }

    fn take_moddocs(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        for (i, c) in self.comments.iter().enumerate() {
            if c.kind == CommentKind::ModDoc && !self.consumed.contains(&i) {
                self.consumed.insert(i);
                out.push(render_comment(c, 0));
            }
        }
        out
    }

    /// Leading comments for a node starting at `node_start_off`:
    /// every unconsumed comment strictly above its first line.
    /// Greedy by design (blank lines never orphan a comment — only
    /// association can shift, never bytes), and overlap-free in
    /// practice: same-line trailing comments are consumed when their
    /// node prints, before any later sibling looks.
    fn leading_for(&mut self, node_start_off: usize) -> Vec<String> {
        let first_line = self.line_of(node_start_off);
        let mut picked: Vec<usize> = Vec::new();
        for (i, c) in self.comments.iter().enumerate() {
            if self.consumed.contains(&i) || c.kind == CommentKind::ModDoc {
                continue;
            }
            if c.end_line < first_line || (c.end_line == first_line && c.start_off < node_start_off)
            {
                picked.push(i);
            }
        }
        let mut out = Vec::new();
        for i in picked {
            self.consumed.insert(i);
            out.push(render_comment(&self.comments[i], 0));
        }
        out
    }

    /// Each comment goes to the LAST node starting on its line
    /// at/before the comment; render it on that node's FIRST printed
    /// line. Returns parallel suffixes (`""` = none) and consumes the
    /// comments, so later leading-grabs cannot double-place them.
    /// Multi-line nodes carry header-line comments on their header —
    /// the only placement stable across reparses.
    fn trailing_suffixes(&mut self, starts: &[usize]) -> Vec<String> {
        // Order candidate nodes by (line, offset) for "last starter".
        let mut order: Vec<usize> = (0..starts.len()).collect();
        order.sort_by_key(|&i| (self.line_of(starts[i]), starts[i]));
        let mut suffixes: Vec<String> = vec![String::new(); starts.len()];
        // Snapshot comment indices (we mutate `consumed` below).
        let idxs: Vec<usize> = (0..self.comments.len()).collect();
        for ci in idxs {
            if self.consumed.contains(&ci) {
                continue;
            }
            let (cline, coff) = (self.comments[ci].start_line, self.comments[ci].start_off);
            if self.comments[ci].kind == CommentKind::ModDoc {
                continue;
            }
            let mut pick: Option<usize> = None;
            for &i in &order {
                if self.line_of(starts[i]) == cline && starts[i] <= coff {
                    pick = Some(i);
                }
            }
            if let Some(i) = pick {
                self.consumed.insert(ci);
                let rendered = render_comment(&self.comments[ci], 0);
                if !suffixes[i].is_empty() {
                    suffixes[i].push(' ');
                }
                suffixes[i].push_str("  ");
                suffixes[i].push_str(&rendered);
            }
        }
        suffixes
    }

    /// Orphaned comment-only lines (after the last node): flush raw.
    fn flush_rest(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        for (i, c) in self.comments.iter().enumerate() {
            if self.consumed.contains(&i) || c.kind == CommentKind::ModDoc {
                continue;
            }
            self.consumed.insert(i);
            out.push(render_comment(c, 0));
        }
        out
    }
}

/// A block comment is placeable iff it owns its lines, or is a
/// single-line trailer (code only before it on its line). Anything
/// else (code after it, code on continuation lines) strands it.
fn block_comment_is_inline(c: &Comment, code_spans: &HashMap<usize, Vec<(usize, usize)>>) -> bool {
    if c.start_line == c.end_line {
        // Single line: refuse only when code starts at/after the comment.
        if let Some(spans) = code_spans.get(&c.start_line) {
            return spans.iter().any(|(s, _)| *s >= c.start_off);
        }
        return false;
    }
    // Multi-line: refuse on code anywhere in the span.
    (c.start_line..=c.end_line).any(|l| code_spans.contains_key(&l))
}

fn render_comment(c: &Comment, level: usize) -> String {
    let pad = INDENT.repeat(level);
    match c.kind {
        CommentKind::Line => {
            let text = c.text.trim();
            if text.is_empty() {
                format!("{pad}#")
            } else {
                format!("{pad}# {text}")
            }
        }
        CommentKind::Doc => {
            let text = c.text.trim();
            if text.is_empty() {
                format!("{pad}##")
            } else {
                format!("{pad}## {text}")
            }
        }
        CommentKind::ModDoc => {
            let text = c.text.trim();
            if text.is_empty() {
                format!("{pad}#")
            } else {
                format!("{pad}# {text}")
            }
        }
        CommentKind::Block => {
            // Body verbatim (may span lines — opaque like `"""`).
            let mut parts = c.text.split('\n').peekable();
            let mut out = String::new();
            if let Some(first) = parts.next() {
                out.push_str(&pad);
                out.push_str("/*");
                out.push_str(first);
                if parts.peek().is_none() {
                    out.push_str("*/");
                    return out;
                }
                for part in parts {
                    out.push('\n');
                    out.push_str(part);
                }
                out.push_str("*/");
            }
            out
        }
    }
}

fn indent_lines(text: &str, level: usize) -> String {
    // (Leading-comment lines from `leading_for` arrive unindented;
    // multi-line block bodies stay raw past the first line.)
    let pad = INDENT.repeat(level);
    let mut lines = text.split('\n');
    let mut out = String::new();
    if let Some(first) = lines.next() {
        out.push_str(&pad);
        out.push_str(first);
        for rest in lines {
            out.push('\n');
            out.push_str(rest);
        }
    }
    out
}

/// Append a same-line suffix to the first non-comment line (the
/// node's own first code line — leading comments stay clean).
/// No-op on empty suffix.
fn append_suffix(lines: &mut Vec<String>, suffix: &str) {
    if suffix.is_empty() {
        return;
    }
    for line in lines.iter_mut() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("/*") {
            continue;
        }
        line.push_str(suffix);
        return;
    }
}

// ── Items ───────────────────────────────────────────────────────────────────

/// Print one top-level item: leading comments, then node lines.
/// `suffix` (precomputed same-line trailing comment) lands on the
/// first code line.
fn print_item(item: &Item, level: usize, cx: &mut Cx, suffix: &str) -> Vec<String> {
    let first_off = item_span(item).start;
    let mut lines: Vec<String> = cx
        .leading_for(first_off)
        .into_iter()
        .map(|l| indent_lines(&l, level))
        .collect();
    let mut body = match item {
        Item::BareDecl(b) => {
            let mut head = format!("{}{}", b.name, print_params_opt(&b.params, cx));
            if let Some(t) = &b.return_ty {
                head.push_str(&format!(" -> {}", print_type(t)));
            }
            head.push(':');
            let mut v = vec![indent_lines(&head, level)];
            v.extend(print_block(&b.body, level + 1, cx));
            v
        }
        Item::UiModel(model) => {
            let mut v = vec![indent_lines(&format!("model {}:", model.name), level)];
            v.extend(print_block(&model.body, level + 1, cx));
            v
        }
        Item::UiPulse(pulse) => {
            print_redesign_function_decl(pulse, level, cx, suffix, "pulse")
        }
        Item::UiSurface(surface) => {
            let head = format!(
                "surface {}({}):",
                surface.name,
                print_params(&surface.params, cx)
            );
            let mut v = vec![indent_lines(&head, level)];
            v.extend(print_block(&surface.body, level + 1, cx));
            v
        }
        Item::UiBind(binding) => {
            let head = format!("bind {}:", print_expr(&binding.target, cx));
            let mut v = vec![indent_lines(&head, level)];
            v.extend(print_block(&binding.body, level + 1, cx));
            v
        }
        Item::Function(f) => {
            if f.extern_abi.is_none() && !f.is_c_abi_export {
                match f.effect {
                    FunctionEffect::Pure => {
                        print_redesign_function_decl(f, level, cx, suffix, "derive")
                    }
                    FunctionEffect::Effectful => {
                        print_redesign_function_decl(f, level, cx, suffix, "shift")
                    }
                    FunctionEffect::Unspecified => {
                        print_function_decl(f, level, cx, true, "")
                    }
                }
            } else {
                print_function_decl(f, level, cx, true, "")
            }
        }
        Item::Task(t) => print_task_decl(t, level, cx),
        // Derive decls print in the exact ADR-018 source form (empty
        // block is load-bearing: the parser rejects a non-empty one).
        Item::Derive(d) => vec![indent_lines(
            &format!("derive {} for {}:", d.trait_name, d.target),
            level,
        )],
        Item::Struct(s) => {
            let text = cx.source.get(s.span.start..).unwrap_or("");
            let role = if text.trim_start().starts_with("archetype ") {
                "archetype"
            } else {
                "struct"
            };
            let mut v = vec![indent_lines(
                &format!("{role} {}{}:", s.name, print_generics(&s.generic_params)),
                level,
            )];
            let starts: Vec<usize> = s.fields.iter().map(|f| f.span.start).collect();
            let suffixes = cx.trailing_suffixes(&starts);
            for (f, suffix) in s.fields.iter().zip(suffixes) {
                for l in cx.leading_for(f.span.start) {
                    v.push(indent_lines(&l, level + 1));
                }
                let mut line =
                    indent_lines(&format!("{}: {}", f.name, print_type(&f.ty)), level + 1);
                line.push_str(&suffix);
                v.push(line);
            }
            v
        }
        Item::Enum(e) => {
            let text = cx.source.get(e.span.start..).unwrap_or("");
            let role = if text.trim_start().starts_with("state ") {
                "state"
            } else {
                "enum"
            };
            let mut v = vec![indent_lines(
                &format!("{role} {}{}:", e.name, print_generics(&e.generic_params)),
                level,
            )];
            let starts: Vec<usize> = e.variants.iter().map(|x| x.span.start).collect();
            let suffixes = cx.trailing_suffixes(&starts);
            for (v2, suffix) in e.variants.iter().zip(suffixes) {
                for l in cx.leading_for(v2.span.start) {
                    v.push(indent_lines(&l, level + 1));
                }
                let mut line = indent_lines(&print_variant(v2), level + 1);
                line.push_str(&suffix);
                v.push(line);
            }
            v
        }
        Item::Trait(t) => {
            let source = cx.source.get(t.span.start..).unwrap_or("");
            let redesigned = source.trim_start().starts_with("contract ");
            let role = if redesigned { "contract" } else { "trait" };
            let mut v = vec![indent_lines(
                &format!("{role} {}{}:", t.name, print_generics(&t.generic_params)),
                level,
            )];
            let starts: Vec<usize> = t.members.iter().map(|m| m.span.start).collect();
            let suffixes = cx.trailing_suffixes(&starts);
            for (m, suffix) in t.members.iter().zip(suffixes) {
                for l in cx.leading_for(m.span.start) {
                    v.push(indent_lines(&l, level + 1));
                }
                let signature = if redesigned {
                    print_contract_sig(m, cx)
                } else {
                    print_sig(m, cx)
                };
                let mut line = indent_lines(&signature, level + 1);
                line.push_str(&suffix);
                v.push(line);
            }
            v
        }
        Item::Impl(ib) => {
            let source = cx.source.get(ib.span.start..).unwrap_or("");
            let head = match (&ib.for_trait, source.trim_start().starts_with("extend ")) {
                (Some(tr), true) => {
                    format!("extend {} with {}:", print_type(&ib.ty), print_type(tr))
                }
                (Some(tr), false) => {
                    format!("impl {} for {}:", print_type(tr), print_type(&ib.ty))
                }
                (None, _) => format!("impl {}:", print_type(&ib.ty)),
            };
            let mut v = vec![indent_lines(&head, level)];
            let starts: Vec<usize> = ib.methods.iter().map(|m| m.span.start).collect();
            let suffixes = cx.trailing_suffixes(&starts);
            for (m, suffix) in ib.methods.iter().zip(suffixes) {
                for l in cx.leading_for(m.span.start) {
                    v.push(indent_lines(&l, level + 1));
                }
                if source.trim_start().starts_with("extend ") {
                    v.extend(print_extend_method(m, level + 1, cx, &suffix));
                } else {
                    v.extend(print_function_decl(m, level + 1, cx, true, &suffix));
                }
            }
            v
        }
        Item::Alias(alias) => vec![indent_lines(
            &format!(
                "alias {}{}: {}",
                alias.name,
                print_generics(&alias.generic_params),
                print_type(&alias.target)
            ),
            level,
        )],
        Item::Const(c) => vec![indent_lines(
            &match &c.ty {
                Some(ty) => format!(
                    "const {}: {} <- {}",
                    c.name,
                    print_type(ty),
                    print_expr(&c.value, cx)
                ),
                None => format!("const {}: {}", c.name, print_expr(&c.value, cx)),
            },
            level,
        )],
        Item::Static(s) => vec![indent_lines(
            &format!(
                "static {}{}: {} = {}",
                if s.mutable { "mut " } else { "" },
                s.name,
                print_type(&s.ty),
                print_expr(&s.value, cx)
            ),
            level,
        )],
        Item::Mod(m) => {
            let mut v = vec![indent_lines(&format!("mod {}:", m.name), level)];
            v.extend(print_stmts(&m.items, level + 1, cx));
            v
        }
        Item::ReExport(import) => {
            let path = import.path.join("::");
            let alias = import
                .alias
                .as_deref()
                .map(|a| format!(" as {a}"))
                .unwrap_or_default();
            vec![indent_lines(&format!("export import {path}{alias}"), level)]
        }
        Item::ExportAll(_) => {
            vec![indent_lines("export *", level)]
        }
        Item::ExportAllExcept(e) => {
            let excluded = e.excluded.join(", ");
            vec![indent_lines(&format!("export * except {excluded}"), level)]
        }
        Item::Export(inner) => {
            let mut v = print_item(inner, level, cx, "");
            prefix_first_code_line(&mut v, "export");
            v
        }
        Item::Public(inner) => print_item(inner, level, cx, ""),
        Item::Private(inner) => {
            let mut v = print_item(inner, level, cx, "");
            prefix_first_code_line(&mut v, "private");
            v
        }
    };
    lines.append(&mut body);
    append_suffix(&mut lines, suffix);
    lines
}

fn uses_colon_update(text: &str) -> bool {
    let mut depth = 0usize;
    let mut quote = None;
    let mut escaped = false;
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let ch = chars[index];
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == delimiter {
                quote = None;
            }
            index += 1;
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => {
                if chars.get(index + 1) != Some(&':') && (index == 0 || chars[index - 1] != ':') {
                    return true;
                }
            }
            '=' if depth == 0 => return false,
            _ => {}
        }
        index += 1;
    }
    false
}

fn prefix_first_code_line(lines: &mut [String], prefix: &str) {
    for line in lines {
        let trimmed = line.trim_start().to_string();
        if trimmed.is_empty()
            || trimmed.starts_with("//")
            || trimmed.starts_with("/*")
            || trimmed.starts_with('#')
        {
            continue;
        }
        let indent_len = line.len() - trimmed.len();
        *line = format!("{}{} {}", &line[..indent_len], prefix, trimmed);
        break;
    }
}

fn item_span(item: &Item) -> compiler::diagnostics::Span {
    match item {
        Item::BareDecl(b) => b.span.clone(),
        Item::UiModel(model) => model.span.clone(),
        Item::UiPulse(pulse) => pulse.span.clone(),
        Item::UiSurface(surface) => surface.span.clone(),
        Item::UiBind(binding) => binding.span.clone(),
        Item::Function(f) => f.span.clone(),
        Item::Task(t) => t.span.clone(),
        Item::Derive(d) => d.span.clone(),
        Item::Struct(s) => s.span.clone(),
        Item::Enum(e) => e.span.clone(),
        Item::Trait(t) => t.span.clone(),
        Item::Impl(ib) => ib.span.clone(),
        Item::Alias(alias) => alias.span.clone(),
        Item::Const(c) => c.span.clone(),
        Item::Mod(m) => m.span.clone(),
        Item::ReExport(r) => r.span.clone(),
        Item::ExportAll(e) => e.span.clone(),
        Item::ExportAllExcept(e) => e.span.clone(),
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => item_span(inner),
        Item::Static(s) => s.span.clone(),
    }
}

fn print_generics(params: &[GenericParam]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let parts: Vec<String> = params
        .iter()
        .map(|g| {
            if g.bounds.is_empty() {
                g.name.clone()
            } else {
                format!("{}: {}", g.name, g.bounds.join(" + "))
            }
        })
        .collect();
    format!("[{}]", parts.join(", "))
}

fn print_params(params: &[Param], cx: &mut Cx) -> String {
    params
        .iter()
        .map(|p| {
            let mut s = format!("{}: {}", p.name, print_type(&p.ty));
            if let Some(d) = &p.default {
                s.push_str(&format!(" <- {}", print_expr(d, cx)));
            }
            s
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn print_params_opt(params: &Option<Vec<Param>>, cx: &mut Cx) -> String {
    match params {
        None => String::new(),
        Some(ps) => format!("({})", print_params(ps, cx)),
    }
}

fn print_sig(sig: &FunctionSig, cx: &mut Cx) -> String {
    let mut s = format!("fn {}({})", sig.name, print_params(&sig.params, cx));
    if let Some(t) = &sig.return_ty {
        s.push_str(&format!(" -> {}", print_type(t)));
    }
    s
}

fn print_contract_sig(sig: &FunctionSig, cx: &mut Cx) -> String {
    let mut s = format!("{}({})", sig.name, print_params(&sig.params, cx));
    if let Some(t) = &sig.return_ty {
        s.push_str(&format!(" -> {}", print_type(t)));
    }
    s
}

fn print_extend_method(
    method: &FunctionDecl,
    level: usize,
    cx: &mut Cx,
    suffix: &str,
) -> Vec<String> {
    let mut head = format!(
        "{}{}({})",
        method.name,
        print_generics(&method.generic_params),
        print_params(&method.params, cx)
    );
    if let Some(ty) = &method.return_ty {
        head.push_str(&format!(" -> {}", print_type(ty)));
    }
    match &method.body {
        FunctionBody::Expr(expr) => {
            let mut lines = vec![indent_lines(
                &format!("{head}: {}", print_expr(expr, cx)),
                level,
            )];
            append_suffix(&mut lines, suffix);
            lines
        }
        FunctionBody::Block(block) => {
            let mut lines = vec![indent_lines(&format!("{head}:"), level)];
            append_suffix(&mut lines, suffix);
            lines.extend(print_block(block, level + 1, cx));
            lines
        }
    }
}

fn print_variant(v: &EnumVariant) -> String {
    if v.fields.is_empty() {
        // Empty parens are LOAD-BEARING: bare `Red` would reparse as a
        // binding (the L-001 trap), never a variant test.
        format!("{}()", v.name)
    } else {
        let parts: Vec<String> = v
            .fields
            .iter()
            .enumerate()
            .map(|(index, ty)| match v.field_names.get(index).and_then(Option::as_deref) {
                Some(name) => format!("{name}: {}", print_type(ty)),
                None => print_type(ty),
            })
            .collect();
        format!("{}({})", v.name, parts.join(", "))
    }
}

/// Function declarations. `with_fn` selects the explicit `fn`
/// spelling (top-level items, impl methods). Statement-level
/// functions print bare — with two load-bearing exceptions, both
/// caught by the equivalence gate during development:
/// - empty parameter lists print WITHOUT parens in bare position:
///   `name():` at statement level reparses as a trailing-block call
///   while `name:` stays a bare function;
/// - single-expression bodies keep `fn` (bare `name: expr` would
///   reparse as a `Decl` statement).
fn print_redesign_function_decl(
    f: &FunctionDecl,
    level: usize,
    cx: &mut Cx,
    suffix: &str,
    role: &str,
) -> Vec<String> {
    let role = if f.is_async {
        format!("async {role}")
    } else {
        role.to_string()
    };
    let mut head = format!(
        "{role} {}{}({})",
        f.name,
        print_generics(&f.generic_params),
        print_params(&f.params, cx)
    );
    if let Some(t) = &f.return_ty {
        head.push_str(&format!(" -> {}", print_type(t)));
    }
    let previous_no_semicolon_join = cx.no_semicolon_join;
    cx.no_semicolon_join = true;
    let lines = match &f.body {
        FunctionBody::Expr(e) => {
            let mut v = vec![indent_lines(&format!("{head}: {}", print_expr(e, cx)), level)];
            append_suffix(&mut v, suffix);
            v
        }
        FunctionBody::Block(b) => {
            let mut v = vec![indent_lines(&format!("{head}:"), level)];
            append_suffix(&mut v, suffix);
            v.extend(print_block(b, level + 1, cx));
            v
        }
    };
    cx.no_semicolon_join = previous_no_semicolon_join;
    lines
}

fn print_function_decl(
    f: &FunctionDecl,
    level: usize,
    cx: &mut Cx,
    with_fn: bool,
    suffix: &str,
) -> Vec<String> {
    let abi_prefix = if let Some(abi) = &f.extern_abi {
        format!("extern \"{abi}\" ")
    } else if f.is_c_abi_export {
        "extern \"C\" export ".to_string()
    } else {
        String::new()
    };
    let expr_body = matches!(f.body, FunctionBody::Expr(_));
    let kw = if with_fn || expr_body { "fn " } else { "" };
    let parens = if !with_fn && !expr_body && f.params.is_empty() {
        String::new()
    } else {
        format!("({})", print_params(&f.params, cx))
    };
    let mut head = format!(
        "{abi_prefix}{kw}{}{}{parens}",
        f.name,
        print_generics(&f.generic_params)
    );
    if let Some(t) = &f.return_ty {
        head.push_str(&format!(" -> {}", print_type(t)));
    }
    if f.extern_abi.is_some() {
        let mut lines = vec![indent_lines(&head, level)];
        append_suffix(&mut lines, suffix);
        return lines;
    }
    match &f.body {
        // Single-expression bodies stay inline (`f(x): x`) — block vs
        // inline is a real AST distinction, not a density choice.
        FunctionBody::Expr(e) => {
            let mut v = vec![indent_lines(&format!("{head}: {}", print_expr(e, cx)), level)];
            append_suffix(&mut v, suffix);
            v
        }
        FunctionBody::Block(b) => {
            let mut v = vec![indent_lines(&format!("{head}:"), level)];
            append_suffix(&mut v, suffix);
            v.extend(print_block(b, level + 1, cx));
            v
        }
    }
}

/// Task declarations (`task name(params): block`). Unlike `fn`, the
/// `task` keyword ALWAYS prints — at statement level there is no bare
/// spelling that reparses as a task (bare `name:` would become a
/// function/decl). Parens always print too: the keyword dispatches
/// unambiguously in the parser, so the `name():`-is-a-call trap that
/// haunts bare functions does not apply. No return type, no generics,
/// always a block body.
fn print_task_decl(t: &TaskDecl, level: usize, cx: &mut Cx) -> Vec<String> {
    let head = format!("task {}({})", t.name, print_params(&t.params, cx));
    let mut v = vec![indent_lines(&format!("{head}:"), level)];
    v.extend(print_block(&t.body, level + 1, cx));
    v
}

// ── Blocks, statements, density ───────────────────────────────────────────────

/// One printed statement: its own lines plus join metadata. Joining
/// only ever merges whole single lines, so comments (which live on
/// their own lines) can never be orphaned — commented statements
/// simply opt out.
struct StmtLines {
    lines: Vec<String>,
    joinable: bool,
}

fn print_block(block: &Block, level: usize, cx: &mut Cx) -> Vec<String> {
    print_stmts(&block.stmts, level, cx)
}

fn print_stmts(stmts: &[Stmt], level: usize, cx: &mut Cx) -> Vec<String> {
    let starts: Vec<usize> = stmts.iter().map(|s| stmt_span(s).start).collect();
    let suffixes = cx.trailing_suffixes(&starts);
    let mut rendered: Vec<StmtLines> = Vec::new();
    for (stmt, suffix) in stmts.iter().zip(suffixes) {
        rendered.push(print_stmt(stmt, level, cx, &suffix));
    }
    // Density heuristic (D3/D4): join runs of tiny single-line
    // statements with `; ` while the joined line fits the cap.
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    if cx.no_semicolon_join {
        return rendered
            .into_iter()
            .flat_map(|statement| statement.lines)
            .collect();
    }
    while i < rendered.len() {
        if !rendered[i].joinable || rendered[i].lines.len() != 1 {
            out.extend(rendered[i].lines.drain(..));
            i += 1;
            continue;
        }
        let mut joined = rendered[i].lines[0].clone();
        let mut j = i + 1;
        while j < rendered.len() && rendered[j].joinable && rendered[j].lines.len() == 1 {
            let candidate = format!("{}; {}", joined, rendered[j].lines[0].trim_start());
            if candidate.len() > LINE_CAP {
                break;
            }
            joined = candidate;
            j += 1;
        }
        // A "run" of one is just the statement itself (no `;` emitted
        // unless the heuristic actually joined something).
        out.push(joined);
        i = j.max(i + 1);
    }
    out
}

fn print_stmt(stmt: &Stmt, level: usize, cx: &mut Cx, suffix: &str) -> StmtLines {
    let pad = INDENT.repeat(level);
    let leading: Vec<String> = cx
        .leading_for(stmt_span(stmt).start)
        .into_iter()
        .map(|l| indent_lines(&l, level))
        .collect();
    let has_leading = !leading.is_empty();
    let code_at = leading.len();
    let mut lines = leading;
    // joinable starts true for the tiny kinds; structural statements,
    // commented statements, and anything spanning lines opt out below.
    // joinable starts true for the tiny kinds; structural statements,
    // commented statements, and anything spanning lines opt out below.
    let mut joinable = matches!(
        stmt,
        Stmt::Let(_)
            | Stmt::Var(_)
            | Stmt::State(_)
            | Stmt::Assign(_)
            | Stmt::Decl(_)
            | Stmt::Expr(_)
    ) && !has_leading
        && suffix.is_empty();
    match stmt {
        Stmt::Let(l) => {
            let text = cx
                .source
                .get(l.span.start..)
                .unwrap_or("")
                .split('\n')
                .next()
                .unwrap_or("");
            let redesigned =
                text.trim_start().starts_with("let ") && text.contains(':') && !text.contains('=');
            if redesigned {
                joinable = false;
                lines.push(format!(
                    "{pad}let {}{}",
                    l.name,
                    l.ty.as_ref()
                        .map(|t| format!(": {} <- {}", print_type(t), print_expr(&l.value, cx)))
                        .unwrap_or_else(|| format!(": {}", print_expr(&l.value, cx)))
                ));
            } else {
                lines.push(format!(
                    "{pad}let {}{} = {}",
                    l.name,
                    l.ty.as_ref()
                        .map(|t| format!(": {}", print_type(t)))
                        .unwrap_or_default(),
                    print_expr(&l.value, cx)
                ));
            }
        }
        Stmt::Var(v) => {
            let text = cx
                .source
                .get(v.span.start..)
                .unwrap_or("")
                .split('\n')
                .next()
                .unwrap_or("");
            let redesigned =
                text.trim_start().starts_with("var ") && text.contains(':') && !text.contains('=');
            if redesigned {
                joinable = false;
                lines.push(format!(
                    "{pad}var {}{}",
                    v.name,
                    v.ty.as_ref()
                        .map(|t| format!(": {} <- {}", print_type(t), print_expr(&v.value, cx)))
                        .unwrap_or_else(|| format!(": {}", print_expr(&v.value, cx)))
                ));
            } else {
                lines.push(format!(
                    "{pad}var {}{} = {}",
                    v.name,
                    v.ty.as_ref()
                        .map(|t| format!(": {}", print_type(t)))
                        .unwrap_or_default(),
                    print_expr(&v.value, cx)
                ));
            }
        }
        // The parser discards `state` annotations (StateStmt has no
        // field for them) — printed without, AST-equal by construction.
        Stmt::State(s) => {
            lines.push(format!("{pad}state {} = {}", s.name, print_expr(&s.value, cx)))
        }
        Stmt::Assign(a) => {
            let text = cx.source.get(a.span.start..).unwrap_or("").split('\n').next().unwrap_or("");
            let target = print_expr(&a.target, cx);
            let value = print_expr(&a.value, cx);
            if matches!(a.op, AssignOp::Eq) && uses_colon_update(text) {
                joinable = false;
                lines.push(format!("{pad}{target}: {value}"));
            } else {
                lines.push(format!(
                    "{pad}{target} {} {value}",
                    assign_op(a.op.clone())
                ));
            }
        }
        Stmt::Expr(e) => {
            let expr_lines = print_expr_stmt(e, level, cx);
            if expr_lines.len() != 1 {
                joinable = false;
            }
            lines.extend(expr_lines);
        }
        Stmt::Return(r) => lines.push(match &r.value {
            Some(v) => format!("{pad}return {}", print_expr(v, cx)),
            None => format!("{pad}return"),
        }),
        Stmt::Break(b) => lines.push(match &b.value {
            Some(v) => format!("{pad}break {}", print_expr(v, cx)),
            None => format!("{pad}break"),
        }),
        Stmt::Continue(_) => lines.push(format!("{pad}continue")),
        Stmt::Defer(d) => lines.push(format!("{pad}defer {}", print_expr(&d.value, cx))),
        Stmt::If(i) => {
            joinable = false;
            lines.push(format!("{pad}if {}:", print_expr(&i.condition, cx)));
            lines.extend(print_block(&i.then_block, level + 1, cx));
            for (cond, blk) in &i.else_if_clauses {
                lines.push(format!("{pad}else if {}:", print_expr(cond, cx)));
                lines.extend(print_block(blk, level + 1, cx));
            }
            if let Some(b) = &i.else_block {
                lines.push(format!("{pad}else:"));
                lines.extend(print_block(b, level + 1, cx));
            }
        }
        Stmt::While(w) => {
            joinable = false;
            lines.push(format!("{pad}while {}:", print_expr(&w.condition, cx)));
            lines.extend(print_block(&w.body, level + 1, cx));
        }
        Stmt::Loop(l) => {
            joinable = false;
            lines.push(format!("{pad}loop:"));
            lines.extend(print_block(&l.body, level + 1, cx));
        }
        Stmt::For(f) => {
            joinable = false;
            lines.push(format!(
                "{pad}for {} in {}:",
                f.binding,
                print_expr(&f.iterable, cx)
            ));
            lines.extend(print_block(&f.body, level + 1, cx));
        }
        Stmt::UiFor(f) => {
            joinable = false;
            lines.push(format!(
                "{pad}for {} in {} key {}:",
                f.binding,
                print_expr(&f.iterable, cx),
                print_expr(&f.key, cx)
            ));
            lines.extend(print_block(&f.body, level + 1, cx));
        }
        Stmt::UiField(field) => {
            lines.push(format!(
                "{pad}{}: {} <- {}",
                field.name,
                print_type(&field.ty),
                print_expr(&field.value, cx)
            ));
        }
        Stmt::Match(m) => {
            joinable = false;
            let text = cx.source.get(m.span.start..).unwrap_or("");
            let kw = if text.trim_start().starts_with("route ") { "route" } else { "match" };
            lines.push(format!("{pad}{kw} {}:", print_expr(&m.scrutinee, cx)));
            let arm_starts: Vec<usize> = m.arms.iter().map(|a| a.span.start).collect();
            let arm_suffixes = cx.trailing_suffixes(&arm_starts);
            for (arm, suffix) in m.arms.iter().zip(arm_suffixes) {
                lines.extend(print_arm(arm, level + 1, cx, &suffix, false));
            }
        }
        Stmt::TaskGroup(block) => {
            joinable = false;
            lines.push(format!("{pad}task_group:"));
            lines.extend(print_block(block, level + 1, cx));
        }
        Stmt::Unsafe(block) => {
            joinable = false;
            lines.push(format!("{pad}unsafe:"));
            lines.extend(print_block(block, level + 1, cx));
        }
        Stmt::Function(f) => {
            joinable = false;
            for line in print_function_decl(f, level, cx, false, "") {
                lines.push(line);
            }
        }
        Stmt::Task(t) => {
            joinable = false;
            for line in print_task_decl(t, level, cx) {
                lines.push(line);
            }
        }
        Stmt::Struct(s) => {
            joinable = false;
            lines.push(format!("{pad}struct {}:", s.name));
            let fpad = INDENT.repeat(level + 1);
            let field_starts: Vec<usize> = s.fields.iter().map(|f| f.span.start).collect();
            let field_suffixes = cx.trailing_suffixes(&field_starts);
            for ((f, suffix), start) in s.fields.iter().zip(field_suffixes).zip(field_starts) {
                for l in cx.leading_for(start) {
                    lines.push(indent_lines(&l, level + 1));
                }
                let mut line = format!("{fpad}{}: {}", f.name, print_type(&f.ty));
                line.push_str(&suffix);
                lines.push(line);
            }
        }
        Stmt::BareField(f) => lines.push(format!("{pad}{}: {}", f.name, print_type(&f.ty))),
        Stmt::Decl(d) => {
            lines.push(format!("{pad}{}: {}", d.name, print_expr(&d.value, cx)))
        }
        Stmt::UiEvent(handler) => {
            joinable = false;
            let captures = handler
                .captures
                .iter()
                .map(|capture| {
                    let prefix = match capture.mode {
                        CaptureMode::Value => "",
                        CaptureMode::Shared => "&",
                        CaptureMode::Mutable => "&mut ",
                    };
                    format!("{prefix}{}", capture.name)
                })
                .collect::<Vec<_>>();
            let mut captures = captures;
            captures.extend(handler.copy_captures.iter().map(|capture| {
                format!(
                    "copy {} as {}",
                    print_expr(&capture.expression, cx),
                    capture.name
                )
            }));
            let captures = captures.join(", ");
            let params = handler
                .params
                .iter()
                .map(|param| {
                    param
                        .ty
                        .as_ref()
                        .map(|ty| format!("{}: {}", param.name, print_type(ty)))
                        .unwrap_or_else(|| param.name.clone())
                })
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!(
                "{pad}on {} [{}]({}):",
                handler.event, captures, params
            ));
            lines.extend(print_block(&handler.body, level + 1, cx));
        }
    }
    // Same-line trailing comment (precomputed across siblings so
    // `;`-shared lines attach to their last starter): lands on the
    // first code line, and opts the statement out of joining.
    if !suffix.is_empty() {
        if let Some(first_code) = lines.get_mut(code_at) {
            first_code.push_str(suffix);
        }
        joinable = false;
    }
    StmtLines { lines, joinable }
}

fn stmt_span(stmt: &Stmt) -> compiler::diagnostics::Span {
    match stmt {
        Stmt::Let(l) => l.span.clone(),
        Stmt::Var(v) => v.span.clone(),
        Stmt::State(s) => s.span.clone(),
        Stmt::Assign(a) => a.span.clone(),
        Stmt::Expr(e) => expr_span(e),
        Stmt::Return(r) => r.span.clone(),
        Stmt::Break(b) => b.span.clone(),
        Stmt::Continue(s) => s.clone(),
        Stmt::Defer(d) => d.span.clone(),
        Stmt::If(i) => i.span.clone(),
        Stmt::While(w) => w.span.clone(),
        Stmt::Loop(l) => l.span.clone(),
        Stmt::For(f) => f.span.clone(),
        Stmt::UiFor(f) => f.span.clone(),
        Stmt::UiField(field) => field.span.clone(),
        Stmt::Match(m) => m.span.clone(),
        Stmt::TaskGroup(block) => block.span.clone(),
        Stmt::Unsafe(block) => block.span.clone(),
        Stmt::Function(f) => f.span.clone(),
        Stmt::Task(t) => t.span.clone(),
        Stmt::Struct(s) => s.span.clone(),
        Stmt::BareField(f) => f.span.clone(),
        Stmt::Decl(d) => d.span.clone(),
        Stmt::UiEvent(handler) => handler.span.clone(),
    }
}

fn expr_span(e: &Expr) -> compiler::diagnostics::Span {
    match e {
        Expr::Literal(_, s) | Expr::Ident(_, s) => s.clone(),
        Expr::Call(c) => c.span.clone(),
        Expr::Member(m) => m.span.clone(),
        Expr::Index(i) => i.span.clone(),
        Expr::BinOp(b) => b.span.clone(),
        Expr::UnaryOp(u) => u.span.clone(),
        Expr::Cast(c) => c.span.clone(),
        Expr::Try(t) => t.span.clone(),
        Expr::Range(r) => r.span.clone(),
        Expr::StringInterp(s) => s.span.clone(),
        Expr::StructLit(s) => s.span.clone(),
        Expr::ListLit(l) => l.span.clone(),
        Expr::Tuple(_, span) => span.clone(),
        Expr::Closure(c) => c.span.clone(),
        Expr::If(if_expr) => if_expr.span.clone(),
        Expr::Route(route) => route.span.clone(),
        Expr::Spread(s) => s.span.clone(),
    }
}

fn assign_op(op: AssignOp) -> &'static str {
    match op {
        AssignOp::Eq => "=",
        AssignOp::PlusEq => "+=",
        AssignOp::MinusEq => "-=",
        AssignOp::StarEq => "*=",
        AssignOp::SlashEq => "/=",
        AssignOp::PercentEq => "%=",
        AssignOp::AmpEq => "&=",
        AssignOp::PipeEq => "|=",
        AssignOp::CaretEq => "^=",
        AssignOp::ShlEq => "<<=",
        AssignOp::ShrEq => ">>=",
    }
}

/// Match arms at `level` (already the arm indent): `pat[ if g]:`
/// plus block lines, or `pat[ if g]: expr` inline. Block-vs-inline
/// is AST-real (MatchBody), never a density choice. `suffix` lands
/// on the head line (the only placement stable across reparses).
fn print_arm(
    arm: &MatchArm,
    level: usize,
    cx: &mut Cx,
    suffix: &str,
    braced_block: bool,
) -> Vec<String> {
    let pad = INDENT.repeat(level);
    let mut head = if arm.is_otherwise {
        "otherwise".to_string()
    } else {
        print_pattern(&arm.pattern)
    };
    if let Some(g) = &arm.guard {
        head.push_str(&format!(" if {}", print_expr(g, cx)));
    }
    let mut lines: Vec<String> = cx
        .leading_for(arm.span.start)
        .into_iter()
        .map(|l| indent_lines(&l, level))
        .collect();
    match &arm.body {
        MatchBody::Expr(e) => lines.push(format!("{pad}{head}: {}", print_expr(e, cx))),
        MatchBody::Block(b) if braced_block => {
            lines.push(format!("{pad}{head}: {{"));
            lines.extend(print_block(b, level + 1, cx));
            lines.push(format!("{pad}}}"));
        }
        MatchBody::Block(b) => {
            lines.push(format!("{pad}{head}:"));
            lines.extend(print_block(b, level + 1, cx));
        }
    }
    append_suffix(&mut lines, suffix);
    lines
}

fn print_pattern(p: &Pattern) -> String {
    match p {
        Pattern::Wildcard(_) => "_".to_string(),
        Pattern::Ident(name, _) => name.clone(),
        Pattern::Literal(lit, _) => print_literal(lit),
        // Empty parens are LOAD-BEARING: bare `Red` would reparse as a
        // binding (the L-001 trap), never a variant test.
        Pattern::Variant(name, subs, _) => {
            if subs.is_empty() {
                format!("{name}()")
            } else {
                let parts: Vec<String> = subs.iter().map(print_pattern).collect();
                format!("{name}({})", parts.join(", "))
            }
        }
        Pattern::NamedVariant(name, fields, _) => {
            let parts: Vec<String> = fields
                .iter()
                .map(|(label, pattern)| format!("{label}: {}", print_pattern(pattern)))
                .collect();
            format!("{name}({})", parts.join(", "))
        }
    }
}

// ── Expressions ───────────────────────────────────────────────────────────────

/// An expression statement: a trailing-block call prints its head +
/// block; everything else is one line. Lines arrive fully indented.
fn print_expr_stmt(e: &Expr, level: usize, cx: &mut Cx) -> Vec<String> {
    let pad = INDENT.repeat(level);
    match e {
        Expr::Call(c) if c.trailing_block.is_some() => {
            let mut v = vec![format!("{pad}{}:", print_call_head(c, level, cx))];
            v.extend(print_block(
                c.trailing_block.as_ref().unwrap(),
                level + 1,
                cx,
            ));
            v
        }
        _ => vec![format!("{pad}{}", print_expr(e, cx))],
    }
}

/// Precedence classes (SYNTAX §9, loosest last). Used only to decide
/// parentheses — never to change meaning.
fn bin_prec(op: &BinOp) -> u8 {
    match op {
        BinOp::Coalesce => 11,
        BinOp::Or => 10,
        BinOp::And => 9,
        BinOp::BitOr => 8,
        BinOp::BitXor => 7,
        BinOp::BitAnd => 6,
        BinOp::Eq | BinOp::Ne => 5,
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => 4,
        BinOp::Range | BinOp::RangeInclusive => 3,
        BinOp::Shl | BinOp::Shr => 2,
        BinOp::Add | BinOp::Sub => 1,
        BinOp::Mul | BinOp::Div | BinOp::Rem => 0,
    }
}

fn bin_op_str(op: &BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Rem => "%",
        BinOp::Eq => "==",
        BinOp::Ne => "!=",
        BinOp::Lt => "<",
        BinOp::Le => "<=",
        BinOp::Gt => ">",
        BinOp::Ge => ">=",
        BinOp::And => "&&",
        BinOp::Or => "||",
        BinOp::BitAnd => "&",
        BinOp::BitOr => "|",
        BinOp::BitXor => "^",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
        BinOp::Range => "..",
        BinOp::RangeInclusive => "..=",
        BinOp::Coalesce => "??",
    }
}

/// Self-delimited in almost every position: literals, idents,
/// member/index chains, plain calls, struct/list literals,
/// interpolation. Everything else parenthesizes in operand, base,
/// callee, and range-end positions.
fn is_atom(e: &Expr) -> bool {
    match e {
        Expr::Literal(_, _)
        | Expr::Ident(_, _)
        | Expr::Member(_)
        | Expr::Index(_)
        | Expr::StructLit(_)
        | Expr::ListLit(_)
        | Expr::StringInterp(_) => true,
        Expr::Call(c) => c.trailing_block.is_none(),
        _ => false,
    }
}

/// Render one side of a binary operator: parenthesize a strictly
/// looser child, or a same-looseness child on the right (all
/// operators are left-associative); ranges and closures always
/// parenthesize (non-associativity and greedy-body hazards);
/// unary/`try` bind tightest and never need them as children.
/// Trailing-block calls cannot occur here per the grammar — meeting
/// one panics loud via `print_expr`, never prints garbage.
fn print_bin_child(e: &Expr, parent_prec: u8, is_right: bool, cx: &mut Cx) -> String {
    let need = match e {
        Expr::BinOp(inner) => {
            let p = bin_prec(&inner.op);
            p > parent_prec || (is_right && p == parent_prec)
        }
        Expr::Range(_) | Expr::Closure(_) => true,
        _ if is_atom(e) => false,
        Expr::UnaryOp(_) | Expr::Try(_) => false,
        _ => true,
    };
    if need {
        format!("({})", print_expr(e, cx))
    } else {
        print_expr(e, cx)
    }
}

/// Operand positions outside binary operators (unary operand, `?`
/// operand, range ends, member/index bases, callees): atoms print
/// bare, as does a nested `try` (postfix binds tightest, so
/// `await x?` needs no parens); everything else — including nested
/// unary (`-(-x)`, never `- -x`) — parenthesizes.
fn print_operand(e: &Expr, cx: &mut Cx) -> String {
    match e {
        _ if is_atom(e) => print_expr(e, cx),
        Expr::Try(_) => print_expr(e, cx),
        _ => format!("({})", print_expr(e, cx)),
    }
}

fn print_expr(e: &Expr, cx: &mut Cx) -> String {
    match e {
        Expr::Literal(lit, _) => print_literal(lit),
        Expr::Ident(name, _) => name.clone(),
        Expr::Call(c) => {
            // Trailing-block calls only exist as direct statements
            // (the grammar never produces them in value position);
            // meeting one here is refused loud rather than printed
            // into an unparseable line.
            if c.trailing_block.is_some() {
                panic!("v2 cannot place a trailing-block call in value position");
            }
            print_call_head(c, 0, cx)
        }
        Expr::Member(m) => {
            let base = if is_atom(&m.object) {
                print_expr(&m.object, cx)
            } else {
                print_operand(&m.object, cx)
            };
            format!("{base}.{}", m.field)
        }
        Expr::Index(i) => {
            let base = if is_atom(&i.object) {
                print_expr(&i.object, cx)
            } else {
                print_operand(&i.object, cx)
            };
            format!("{base}[{}]", print_expr(&i.index, cx))
        }
        Expr::BinOp(b) => {
            let op = bin_op_str(&b.op);
            let prec = bin_prec(&b.op);
            let left = print_bin_child(&b.left, prec, false, cx);
            let right = print_bin_child(&b.right, prec, true, cx);
            format!("{left} {op} {right}")
        }
        Expr::UnaryOp(u) => {
            let op = match &u.op {
                UnaryOp::Neg => "-",
                UnaryOp::Not => "!",
                UnaryOp::BitNot => "~",
                UnaryOp::Await => "await ",
                UnaryOp::Spawn => "spawn ",
                UnaryOp::AddressOf => "&",
                UnaryOp::AddressOfMut => "&mut ",
                UnaryOp::RawAddressOf => "&raw const ",
                UnaryOp::RawAddressOfMut => "&raw mut ",
                UnaryOp::Deref => "*",
            };
            format!("{op}{}", print_operand(&u.operand, cx))
        }
        Expr::Cast(c) => format!(
            "{} as {}",
            print_operand(&c.expression, cx),
            print_type(&c.target)
        ),
        Expr::Try(t)
            if matches!(
                t.expr.as_ref(),
                Expr::UnaryOp(UnaryOpExpr {
                    op: UnaryOp::Await,
                    ..
                })
            ) =>
        {
            format!("{}?", print_expr(&t.expr, cx))
        }
        Expr::Try(t) => format!("{}?", print_operand(&t.expr, cx)),
        Expr::Range(r) => {
            let op = if r.inclusive { "..=" } else { ".." };
            format!(
                "{}{op}{}",
                print_operand(&r.start, cx),
                print_operand(&r.end, cx)
            )
        }
        Expr::StringInterp(s) => {
            let mut out = String::from("\"");
            for part in &s.parts {
                match part {
                    InterpPart::Literal(text) => out.push_str(&escape_string(text)),
                    InterpPart::Expr(e) => {
                        out.push('{');
                        out.push_str(&print_expr(e, cx));
                        out.push('}');
                    }
                }
            }
            out.push('"');
            out
        }
        Expr::StructLit(s) => print_struct_lit(s, cx),
        Expr::Route(route) => print_route_expr(route, cx),
        Expr::ListLit(l) => {
            let elems: Vec<String> = l.elements.iter().map(|element| print_expr(element, cx)).collect();
            print_broken("[", "]", &elems, ",")
        }
        Expr::Tuple(elements, _) => {
            let elems: Vec<String> = elements.iter().map(|element| print_expr(element, cx)).collect();
            format!("({},)", elems.join(", "))
        }
        Expr::Closure(c) => {
            let params = c
                .params
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    let mutable = c.param_mutability.get(index).copied().unwrap_or(false);
                    let annotation = c
                        .param_types
                        .get(index)
                        .and_then(Option::as_ref)
                        .map(|ty| format!(": {}", print_type(ty)))
                        .unwrap_or_default();
                    format!("{}{}{}", if mutable { "var " } else { "" }, name, annotation)
                })
                .collect::<Vec<_>>();
            if c.legacy_implicit_captures {
                let delimiter = if params.is_empty() {
                    "||".to_string()
                } else {
                    format!("|{}|", params.join(", "))
                };
                return format!("{delimiter} {}", print_expr(&c.body, cx));
            }
            let captures = c
                .captures
                .iter()
                .map(|capture| match capture.mode {
                    CaptureMode::Value => capture.name.clone(),
                    CaptureMode::Shared => format!("&{}", capture.name),
                    CaptureMode::Mutable => format!("&mut {}", capture.name),
                })
                .collect::<Vec<_>>();
            let captures = if captures.is_empty() {
                String::new()
            } else {
                format!("[{}]", captures.join(", "))
            };
            let params = if c.params.len() == 1
                && c
                    .param_types
                    .first()
                    .and_then(Option::as_ref)
                    .is_none()
                && !c.param_mutability.first().copied().unwrap_or(false)
            {
                params[0].clone()
            } else {
                format!("({})", params.join(", "))
            };
            format!("\\{captures}{params} => {}", print_expr(&c.body, cx))
        }
        Expr::If(if_expr) => print_if_expr(if_expr, cx),
        Expr::Spread(s) => format!("...{}", print_expr(&s.expr, cx)),
    }
}

fn print_inline_block_expr(block: &Block, cx: &mut Cx) -> String {
    block
        .stmts
        .iter()
        .rev()
        .find_map(|stmt| match stmt {
            Stmt::Expr(expr) => Some(print_expr(expr, cx)),
            Stmt::Return(return_stmt) => return_stmt
                .value
                .as_ref()
                .map(|expr| format!("return {}", print_expr(expr, cx))),
            _ => None,
        })
        .unwrap_or_else(|| "()".to_string())
}

fn print_if_expr(if_expr: &IfStmt, cx: &mut Cx) -> String {
    let mut out = format!(
        "if {}: {}",
        print_expr(&if_expr.condition, cx),
        print_inline_block_expr(&if_expr.then_block, cx)
    );
    for (condition, block) in &if_expr.else_if_clauses {
        out.push_str(&format!(
            " else if {}: {}",
            print_expr(condition, cx),
            print_inline_block_expr(block, cx)
        ));
    }
    if let Some(block) = &if_expr.else_block {
        out.push_str(&format!(
            " else: {}",
            print_inline_block_expr(block, cx)
        ));
    }
    out
}

fn print_route_expr(route: &RouteExpr, cx: &mut Cx) -> String {
    let scrutinee = print_expr(&route.scrutinee, cx);
    let level = cx.indent_level_at(route.span.start);
    let mut rows = Vec::new();
    for arm in &route.arms {
        rows.extend(print_arm(arm, level + 1, cx, "", true));
    }
    let pad = INDENT.repeat(level);
    format!("route {scrutinee}: {{\n{}\n{pad}}}", rows.join("\n"))
}

// ── Calls, struct literals, breaking ──────────────────────────────────────────

/// Call head without trailing block (`f(a, label: b)`). Breaks past
/// the cap (SYNTAX §7 works both directions); `level` feeds only the
/// width estimate (nested calls approximate — deterministic, so the
/// idempotency gate still holds exactly).
fn print_call_head(c: &CallExpr, level: usize, cx: &mut Cx) -> String {
    let callee = if is_atom(&c.callee) {
        print_expr(&c.callee, cx)
    } else {
        print_operand(&c.callee, cx)
    };
    let args: Vec<String> = c
        .args
        .iter()
        .map(|a| match &a.label {
            Some(l) => format!("{l}: {}", print_expr(&a.value, cx)),
            None => print_expr(&a.value, cx),
        })
        .collect();
    let one_line = format!("{callee}({})", args.join(", "));
    if level * INDENT.len() + one_line.len() <= LINE_CAP {
        return one_line;
    }
    // Broken form: one argument per line, trailing comma (accepted by
    // the argument-list grammar — the equivalence gate proves it).
    let pad = INDENT.repeat(level + 1);
    let mut out = format!("{callee}(\n");
    for a in &args {
        out.push_str(&pad);
        out.push_str(a);
        out.push_str(",\n");
    }
    out.push_str(&INDENT.repeat(level));
    out.push(')');
    out
}

fn print_struct_lit(s: &StructLitExpr, cx: &mut Cx) -> String {
    if s.fields.is_empty() {
        return format!("{} {{}}", s.name);
    }
    let fields: Vec<String> = s
        .fields
        .iter()
        .map(|f| match f {
            StructField::Named(name, v) => format!("{name}: {}", print_expr(v, cx)),
            StructField::Spread(e) => format!("...{}", print_expr(e, cx)),
        })
        .collect();
    let one_line = format!("{} {{ {} }}", s.name, fields.join(", "));
    if one_line.len() <= LINE_CAP {
        return one_line;
    }
    let mut out = format!("{} {{\n", s.name);
    for f in &fields {
        out.push_str(INDENT);
        out.push_str(f);
        out.push_str(",\n");
    }
    out.push('}');
    out
}

/// `[`/`]`-style breaking shared by list literals: single line when
/// it fits, one element per line with trailing commas otherwise.
fn print_broken(open: &str, close: &str, elems: &[String], sep: &str) -> String {
    if elems.is_empty() {
        return format!("{open}{close}");
    }
    let one_line = format!("{open}{}{close}", elems.join(&format!("{sep} ")));
    if one_line.len() <= LINE_CAP {
        return one_line;
    }
    let mut out = format!("{open}\n");
    for e in elems {
        out.push_str(INDENT);
        out.push_str(e);
        out.push_str(sep);
        out.push('\n');
    }
    out.push_str(close);
    out
}

fn print_import(import: &ImportDecl) -> String {
    match &import.alias {
        Some(a) => format!("import {} as {a}", import.path.join("::")),
        None => format!("import {}", import.path.join("::")),
    }
}

fn print_type(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Named(name, args, _) => {
            if args.is_empty() {
                name.clone()
            } else {
                let parts: Vec<String> = args.iter().map(print_type).collect();
                format!("{name}[{}]", parts.join(", "))
            }
        }
        TypeExpr::Tuple(elems, _) => {
            let parts: Vec<String> = elems.iter().map(print_type).collect();
            format!("({})", parts.join(", "))
        }
        TypeExpr::Collection(inner, _) => format!("[{}]", print_type(inner)),
        TypeExpr::FixedArray(inner, len, _) => format!("[{}; {}]", print_type(inner), len),
        TypeExpr::Pointer(inner, is_mut, _) => format!(
            "*{} {}",
            if *is_mut { "mut" } else { "const" },
            print_type(inner)
        ),
        TypeExpr::Reference(inner, is_mut, _) => {
            format!("&{}{}", if *is_mut { "mut " } else { "" }, print_type(inner))
        }
        TypeExpr::Function(params, ret, _) => {
            let parts: Vec<String> = params.iter().map(print_type).collect();
            format!("({}) -> {}", parts.join(", "), print_type(ret))
        }
        TypeExpr::CFunction(params, ret, _) => {
            let parts: Vec<String> = params.iter().map(print_type).collect();
            format!(
                "extern \"C\" fn({}) -> {}",
                parts.join(", "),
                print_type(ret)
            )
        }
    }
}

// ── Literals (reparse-stable spellings) ───────────────────────────────────────

fn print_literal(lit: &Literal) -> String {
    match lit {
        // Decimal always (hex/octal/binary spellings are values, and
        // the canonical form is decimal).
        Literal::Int(n) => n.to_string(),
        // Debug guarantees a reparseable float (`1.0` never `1`).
        Literal::Float(f) => format!("{f:?}"),
        Literal::Bool(b) => b.to_string(),
        Literal::Char(c) => format!("'{}'", escape_char(*c)),
        Literal::String(s) => format!("\"{}\"", escape_string(s)),
        Literal::Null => "null".to_string(),
    }
}

/// Escape for `"` strings. Braces always become `\{`/`\}` (the lexer's brace
/// escapes, NOT doubled braces): an unescaped `{` in a string starts
/// interpolation, so a literal brace must always be escaped - for plain
/// literals and interpolation text alike.
fn escape_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\0' => out.push_str("\\0"),
            '{' => out.push_str("\\{"),
            '}' => out.push_str("\\}"),
            c if (c as u32) < 0x20 || (0x7f..=0x9f).contains(&(c as u32)) => {
                out.push_str(&format!("\\u{{{:x}}}", c as u32))
            }
            c => out.push(c),
        }
    }
    out
}

fn escape_char(c: char) -> String {
    match c {
        '\n' => "\\n".to_string(),
        '\t' => "\\t".to_string(),
        '\r' => "\\r".to_string(),
        '\\' => "\\\\".to_string(),
        '\'' => "\\'".to_string(),
        '\0' => "\\0".to_string(),
        c if (c as u32) < 0x20 || (0x7f..=0x9f).contains(&(c as u32)) => {
            format!("\\u{{{:x}}}", c as u32)
        }
        c => c.to_string(),
    }
}

// ── AST equivalence (spans ignored) ───────────────────────────────────────────
// The v2 gate: the output must reparse to the same tree. Spans always
// differ (bytes moved), so every node compares semantic content only.
// Floats compare with `==` (no NaN literal exists in the surface
// syntax, so the NaN caveat cannot trigger from real parses).

fn ast_eq_program(a: &Program, b: &Program) -> bool {
    a.imports.len() == b.imports.len()
        && a.imports
            .iter()
            .zip(&b.imports)
            .all(|(x, y)| x.path == y.path && x.alias == y.alias)
        && a.items.len() == b.items.len()
        && a.items.iter().zip(&b.items).all(|(x, y)| ast_eq_item(x, y))
}

fn ast_eq_item(a: &Item, b: &Item) -> bool {
    match (a, b) {
        (Item::BareDecl(x), Item::BareDecl(y)) => {
            x.name == y.name
                && ast_eq_params_opt(&x.params, &y.params)
                && ast_eq_type_opt(&x.return_ty, &y.return_ty)
                && ast_eq_block(&x.body, &y.body)
        }
        (Item::UiModel(x), Item::UiModel(y)) => {
            x.name == y.name && ast_eq_block(&x.body, &y.body)
        }
        (Item::UiPulse(x), Item::UiPulse(y)) => ast_eq_function(x, y),
        (Item::UiSurface(x), Item::UiSurface(y)) => {
            x.name == y.name
                && ast_eq_params(&x.params, &y.params)
                && ast_eq_block(&x.body, &y.body)
        }
        (Item::UiBind(x), Item::UiBind(y)) => {
            ast_eq_expr(&x.target, &y.target) && ast_eq_block(&x.body, &y.body)
        }
        (Item::Function(x), Item::Function(y)) => ast_eq_function(x, y),
        (Item::Task(x), Item::Task(y)) => {
            x.name == y.name
                && ast_eq_params(&x.params, &y.params)
                && ast_eq_block(&x.body, &y.body)
        }
        (Item::Derive(x), Item::Derive(y)) => x.trait_name == y.trait_name && x.target == y.target,
        (Item::Struct(x), Item::Struct(y)) => {
            x.name == y.name
                && ast_eq_generics(&x.generic_params, &y.generic_params)
                && x.fields.len() == y.fields.len()
                && x.fields
                    .iter()
                    .zip(&y.fields)
                    .all(|(f, g)| f.name == g.name && ast_eq_type(&f.ty, &g.ty))
        }
        (Item::Enum(x), Item::Enum(y)) => {
            x.name == y.name
                && ast_eq_generics(&x.generic_params, &y.generic_params)
                && x.variants.len() == y.variants.len()
                && x.variants.iter().zip(&y.variants).all(|(v, w)| {
                    v.name == w.name
                        && v.fields.len() == w.fields.len()
                        && v.fields
                            .iter()
                            .zip(&w.fields)
                            .all(|(s, t)| ast_eq_type(s, t))
                        && v.field_names == w.field_names
                })
        }
        (Item::Trait(x), Item::Trait(y)) => {
            x.name == y.name
                && ast_eq_generics(&x.generic_params, &y.generic_params)
                && x.members.len() == y.members.len()
                && x.members
                    .iter()
                    .zip(&y.members)
                    .all(|(m, n)| ast_eq_sig(m, n))
        }
        (Item::Impl(x), Item::Impl(y)) => {
            ast_eq_type(&x.ty, &y.ty)
                && ast_eq_type_opt(&x.for_trait, &y.for_trait)
                && x.methods.len() == y.methods.len()
                && x.methods
                    .iter()
                    .zip(&y.methods)
                    .all(|(m, n)| ast_eq_function(m, n))
        }
        (Item::Alias(x), Item::Alias(y)) => {
            x.name == y.name
                && ast_eq_generics(&x.generic_params, &y.generic_params)
                && ast_eq_type(&x.target, &y.target)
        }
        (Item::Const(x), Item::Const(y)) => {
            x.name == y.name
                && ast_eq_type_opt(&x.ty, &y.ty)
                && ast_eq_expr(&x.value, &y.value)
        }
        (Item::Mod(x), Item::Mod(y)) => {
            x.name == y.name
                && x.items.len() == y.items.len()
                && x.items.iter().zip(&y.items).all(|(m, n)| ast_eq_stmt(m, n))
        }
        (Item::ReExport(x), Item::ReExport(y)) => x.path == y.path && x.alias == y.alias,
        (Item::ExportAll(_), Item::ExportAll(_)) => true,
        (Item::ExportAllExcept(x), Item::ExportAllExcept(y)) => x.excluded == y.excluded,
        (Item::Export(x), Item::Export(y))
        | (Item::Public(x), Item::Public(y))
        | (Item::Private(x), Item::Private(y)) => ast_eq_item(x, y),
        _ => false,
    }
}

fn ast_eq_function(a: &FunctionDecl, b: &FunctionDecl) -> bool {
    a.name == b.name
        && a.effect == b.effect
        && a.is_async == b.is_async
        && ast_eq_generics(&a.generic_params, &b.generic_params)
        && ast_eq_params(&a.params, &b.params)
        && ast_eq_type_opt(&a.return_ty, &b.return_ty)
        && match (&a.body, &b.body) {
            (FunctionBody::Block(x), FunctionBody::Block(y)) => ast_eq_block(x, y),
            (FunctionBody::Expr(x), FunctionBody::Expr(y)) => ast_eq_expr(x, y),
            _ => false,
        }
}

fn ast_eq_sig(a: &FunctionSig, b: &FunctionSig) -> bool {
    a.name == b.name
        && ast_eq_generics(&a.generic_params, &b.generic_params)
        && ast_eq_params(&a.params, &b.params)
        && ast_eq_type_opt(&a.return_ty, &b.return_ty)
}

fn ast_eq_generics(a: &[GenericParam], b: &[GenericParam]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.name == y.name && x.bounds == y.bounds)
}

fn ast_eq_params(a: &[Param], b: &[Param]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.name == y.name
                && ast_eq_type(&x.ty, &y.ty)
                && match (&x.default, &y.default) {
                    (None, None) => true,
                    (Some(p), Some(q)) => ast_eq_expr(p, q),
                    _ => false,
                }
        })
}

fn ast_eq_params_opt(a: &Option<Vec<Param>>, b: &Option<Vec<Param>>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => ast_eq_params(x, y),
        _ => false,
    }
}

fn ast_eq_block(a: &Block, b: &Block) -> bool {
    a.stmts.len() == b.stmts.len() && a.stmts.iter().zip(&b.stmts).all(|(x, y)| ast_eq_stmt(x, y))
}

fn ast_eq_stmt(a: &Stmt, b: &Stmt) -> bool {
    match (a, b) {
        (Stmt::Let(x), Stmt::Let(y)) => {
            x.name == y.name && ast_eq_type_opt(&x.ty, &y.ty) && ast_eq_expr(&x.value, &y.value)
        }
        (Stmt::Var(x), Stmt::Var(y)) => {
            x.name == y.name && ast_eq_type_opt(&x.ty, &y.ty) && ast_eq_expr(&x.value, &y.value)
        }
        (Stmt::State(x), Stmt::State(y)) => x.name == y.name && ast_eq_expr(&x.value, &y.value),
        (Stmt::Assign(x), Stmt::Assign(y)) => {
            x.op == y.op && ast_eq_expr(&x.target, &y.target) && ast_eq_expr(&x.value, &y.value)
        }
        (Stmt::Expr(x), Stmt::Expr(y)) => ast_eq_expr(x, y),
        (Stmt::Return(x), Stmt::Return(y)) => match (&x.value, &y.value) {
            (None, None) => true,
            (Some(p), Some(q)) => ast_eq_expr(p, q),
            _ => false,
        },
        (Stmt::Break(x), Stmt::Break(y)) => match (&x.value, &y.value) {
            (None, None) => true,
            (Some(p), Some(q)) => ast_eq_expr(p, q),
            _ => false,
        },
        (Stmt::Continue(_), Stmt::Continue(_)) => true,
        (Stmt::Defer(x), Stmt::Defer(y)) => ast_eq_expr(&x.value, &y.value),
        (Stmt::If(x), Stmt::If(y)) => {
            ast_eq_expr(&x.condition, &y.condition)
                && ast_eq_block(&x.then_block, &y.then_block)
                && x.else_if_clauses.len() == y.else_if_clauses.len()
                && x.else_if_clauses
                    .iter()
                    .zip(&y.else_if_clauses)
                    .all(|((c1, b1), (c2, b2))| ast_eq_expr(c1, c2) && ast_eq_block(b1, b2))
                && match (&x.else_block, &y.else_block) {
                    (None, None) => true,
                    (Some(p), Some(q)) => ast_eq_block(p, q),
                    _ => false,
                }
        }
        (Stmt::While(x), Stmt::While(y)) => {
            ast_eq_expr(&x.condition, &y.condition) && ast_eq_block(&x.body, &y.body)
        }
        (Stmt::Loop(x), Stmt::Loop(y)) => ast_eq_block(&x.body, &y.body),
        (Stmt::For(x), Stmt::For(y)) => {
            x.binding == y.binding
                && ast_eq_expr(&x.iterable, &y.iterable)
                && ast_eq_block(&x.body, &y.body)
        }
        (Stmt::UiFor(x), Stmt::UiFor(y)) => {
            x.binding == y.binding
                && ast_eq_expr(&x.iterable, &y.iterable)
                && ast_eq_expr(&x.key, &y.key)
                && ast_eq_block(&x.body, &y.body)
        }
        (Stmt::UiField(x), Stmt::UiField(y)) => {
            x.name == y.name && ast_eq_type(&x.ty, &y.ty) && ast_eq_expr(&x.value, &y.value)
        }
        (Stmt::Match(x), Stmt::Match(y)) => {
            ast_eq_expr(&x.scrutinee, &y.scrutinee)
                && x.arms.len() == y.arms.len()
                && x.arms
                    .iter()
                    .zip(&y.arms)
                    .all(|(p, q)| ast_eq_match_arm(p, q))
        }
        (Stmt::Unsafe(x), Stmt::Unsafe(y)) => ast_eq_block(x, y),
        (Stmt::TaskGroup(x), Stmt::TaskGroup(y)) => ast_eq_block(x, y),
        (Stmt::Function(x), Stmt::Function(y)) => ast_eq_function(x, y),
        (Stmt::Task(x), Stmt::Task(y)) => {
            x.name == y.name
                && ast_eq_params(&x.params, &y.params)
                && ast_eq_block(&x.body, &y.body)
        }
        (Stmt::Struct(x), Stmt::Struct(y)) => {
            ast_eq_item(&Item::Struct(x.clone()), &Item::Struct(y.clone()))
        }
        (Stmt::BareField(x), Stmt::BareField(y)) => x.name == y.name && ast_eq_type(&x.ty, &y.ty),
        (Stmt::Decl(x), Stmt::Decl(y)) => x.name == y.name && ast_eq_expr(&x.value, &y.value),
        (Stmt::UiEvent(x), Stmt::UiEvent(y)) => {
            x.event == y.event
                && x.captures.len() == y.captures.len()
                && x.captures
                    .iter()
                    .zip(&y.captures)
                    .all(|(a, b)| a.name == b.name && a.mode == b.mode)
                && x.copy_captures.len() == y.copy_captures.len()
                && x.copy_captures.iter().zip(&y.copy_captures).all(|(a, b)| {
                    a.name == b.name && ast_eq_expr(&a.expression, &b.expression)
                })
                && x.params.len() == y.params.len()
                && x.params
                    .iter()
                    .zip(&y.params)
                    .all(|(a, b)| a.name == b.name && ast_eq_type_opt(&a.ty, &b.ty))
                && ast_eq_block(&x.body, &y.body)
        }
        _ => false,
    }
}

fn ast_eq_pattern(a: &Pattern, b: &Pattern) -> bool {
    match (a, b) {
        (Pattern::Wildcard(_), Pattern::Wildcard(_)) => true,
        (Pattern::Ident(x, _), Pattern::Ident(y, _)) => x == y,
        (Pattern::Literal(x, _), Pattern::Literal(y, _)) => ast_eq_literal(x, y),
        (Pattern::Variant(x, xs, _), Pattern::Variant(y, ys, _)) => {
            x == y && xs.len() == ys.len() && xs.iter().zip(ys).all(|(p, q)| ast_eq_pattern(p, q))
        }
        (Pattern::NamedVariant(x, xs, _), Pattern::NamedVariant(y, ys, _)) => {
            x == y
                && xs.len() == ys.len()
                && xs
                    .iter()
                    .zip(ys)
                    .all(|((xn, xp), (yn, yp))| xn == yn && ast_eq_pattern(xp, yp))
        }
        _ => false,
    }
}

fn ast_eq_match_arm(a: &MatchArm, b: &MatchArm) -> bool {
    a.is_otherwise == b.is_otherwise
        && ast_eq_pattern(&a.pattern, &b.pattern)
        && match (&a.guard, &b.guard) {
            (None, None) => true,
            (Some(x), Some(y)) => ast_eq_expr(x, y),
            _ => false,
        }
        && match (&a.body, &b.body) {
            (MatchBody::Block(x), MatchBody::Block(y)) => ast_eq_block(x, y),
            (MatchBody::Expr(x), MatchBody::Expr(y)) => ast_eq_expr(x, y),
            _ => false,
        }
}

fn ast_eq_literal(a: &Literal, b: &Literal) -> bool {
    match (a, b) {
        (Literal::Int(x), Literal::Int(y)) => x == y,
        (Literal::Float(x), Literal::Float(y)) => x == y,
        (Literal::Bool(x), Literal::Bool(y)) => x == y,
        (Literal::Char(x), Literal::Char(y)) => x == y,
        (Literal::String(x), Literal::String(y)) => x == y,
        (Literal::Null, Literal::Null) => true,
        _ => false,
    }
}

fn ast_eq_type(a: &TypeExpr, b: &TypeExpr) -> bool {
    match (a, b) {
        (TypeExpr::Named(x, xs, _), TypeExpr::Named(y, ys, _)) => {
            x == y && xs.len() == ys.len() && xs.iter().zip(ys).all(|(s, t)| ast_eq_type(s, t))
        }
        (TypeExpr::Tuple(x, _), TypeExpr::Tuple(y, _)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(s, t)| ast_eq_type(s, t))
        }
        (TypeExpr::Collection(x, _), TypeExpr::Collection(y, _)) => ast_eq_type(x, y),
        (TypeExpr::FixedArray(x, x_len, _), TypeExpr::FixedArray(y, y_len, _)) => {
            x_len == y_len && ast_eq_type(x, y)
        }
        (TypeExpr::Pointer(x, x_mut, _), TypeExpr::Pointer(y, y_mut, _)) => {
            x_mut == y_mut && ast_eq_type(x, y)
        }
        (TypeExpr::Reference(x, x_mut, _), TypeExpr::Reference(y, y_mut, _)) => {
            x_mut == y_mut && ast_eq_type(x, y)
        }
        (TypeExpr::Function(xp, xr, _), TypeExpr::Function(yp, yr, _)) => {
            xp.len() == yp.len()
                && xp.iter().zip(yp).all(|(s, t)| ast_eq_type(s, t))
                && ast_eq_type(xr, yr)
        }
        (TypeExpr::CFunction(xp, xr, _), TypeExpr::CFunction(yp, yr, _)) => {
            xp.len() == yp.len()
                && xp.iter().zip(yp).all(|(s, t)| ast_eq_type(s, t))
                && ast_eq_type(xr, yr)
        }
        _ => false,
    }
}

fn ast_eq_type_opt(a: &Option<TypeExpr>, b: &Option<TypeExpr>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => ast_eq_type(x, y),
        _ => false,
    }
}

fn ast_eq_expr(a: &Expr, b: &Expr) -> bool {
    match (a, b) {
        (Expr::Literal(x, _), Expr::Literal(y, _)) => ast_eq_literal(x, y),
        (Expr::Ident(x, _), Expr::Ident(y, _)) => x == y,
        (Expr::Call(x), Expr::Call(y)) => {
            ast_eq_expr(&x.callee, &y.callee)
                && x.args.len() == y.args.len()
                && x.args
                    .iter()
                    .zip(&y.args)
                    .all(|(p, q)| p.label == q.label && ast_eq_expr(&p.value, &q.value))
                && match (&x.trailing_block, &y.trailing_block) {
                    (None, None) => true,
                    (Some(p), Some(q)) => ast_eq_block(p, q),
                    _ => false,
                }
        }
        (Expr::Member(x), Expr::Member(y)) => {
            x.field == y.field && ast_eq_expr(&x.object, &y.object)
        }
        (Expr::Index(x), Expr::Index(y)) => {
            ast_eq_expr(&x.object, &y.object) && ast_eq_expr(&x.index, &y.index)
        }
        (Expr::BinOp(x), Expr::BinOp(y)) => {
            x.op == y.op && ast_eq_expr(&x.left, &y.left) && ast_eq_expr(&x.right, &y.right)
        }
        (Expr::UnaryOp(x), Expr::UnaryOp(y)) => x.op == y.op && ast_eq_expr(&x.operand, &y.operand),
        (Expr::Cast(x), Expr::Cast(y)) => {
            ast_eq_expr(&x.expression, &y.expression) && ast_eq_type(&x.target, &y.target)
        }
        (Expr::Try(x), Expr::Try(y)) => ast_eq_expr(&x.expr, &y.expr),
        (Expr::Range(x), Expr::Range(y)) => {
            x.inclusive == y.inclusive
                && ast_eq_expr(&x.start, &y.start)
                && ast_eq_expr(&x.end, &y.end)
        }
        (Expr::StringInterp(x), Expr::StringInterp(y)) => {
            x.parts.len() == y.parts.len()
                && x.parts.iter().zip(&y.parts).all(|(p, q)| match (p, q) {
                    (InterpPart::Literal(s), InterpPart::Literal(t)) => s == t,
                    (InterpPart::Expr(s), InterpPart::Expr(t)) => ast_eq_expr(s, t),
                    _ => false,
                })
        }
        (Expr::StructLit(x), Expr::StructLit(y)) => {
            x.name == y.name
                && x.fields.len() == y.fields.len()
                && x.fields.iter().zip(&y.fields).all(|(p, q)| match (p, q) {
                    (StructField::Named(pn, pv), StructField::Named(qn, qv)) => {
                        pn == qn && ast_eq_expr(pv, qv)
                    }
                    (StructField::Spread(p), StructField::Spread(q)) => ast_eq_expr(p, q),
                    _ => false,
                })
        }
        (Expr::ListLit(x), Expr::ListLit(y)) => {
            x.elements.len() == y.elements.len()
                && x.elements
                    .iter()
                    .zip(&y.elements)
                    .all(|(p, q)| ast_eq_expr(p, q))
        }
        (Expr::Tuple(x, _), Expr::Tuple(y, _)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| ast_eq_expr(p, q))
        }
        (Expr::Closure(x), Expr::Closure(y)) => {
            x.params == y.params
                && x.param_mutability == y.param_mutability
                && x.param_types.len() == y.param_types.len()
                && x.param_types
                    .iter()
                    .zip(&y.param_types)
                    .all(|(left, right)| ast_eq_type_opt(left, right))
                && x.legacy_implicit_captures == y.legacy_implicit_captures
                && x.captures.len() == y.captures.len()
                && x.captures
                    .iter()
                    .zip(&y.captures)
                    .all(|(left, right)| {
                        left.name == right.name && left.mode == right.mode
                    })
                && ast_eq_expr(&x.body, &y.body)
        }
        (Expr::Route(x), Expr::Route(y)) => {
            ast_eq_expr(&x.scrutinee, &y.scrutinee)
                && x.arms.len() == y.arms.len()
                && x.arms
                    .iter()
                    .zip(&y.arms)
                    .all(|(p, q)| ast_eq_match_arm(p, q))
        }
        (Expr::If(x), Expr::If(y)) => {
            ast_eq_expr(&x.condition, &y.condition)
                && ast_eq_block(&x.then_block, &y.then_block)
                && x.else_if_clauses.len() == y.else_if_clauses.len()
                && x
                    .else_if_clauses
                    .iter()
                    .zip(&y.else_if_clauses)
                    .all(|((cx, bx), (cy, by))| ast_eq_expr(cx, cy) && ast_eq_block(bx, by))
                && match (&x.else_block, &y.else_block) {
                    (None, None) => true,
                    (Some(left), Some(right)) => ast_eq_block(left, right),
                    _ => false,
                }
        }
        (Expr::Spread(x), Expr::Spread(y)) => ast_eq_expr(&x.expr, &y.expr),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redesign_core_forms_round_trip() {
        let src = "archetype Point:\n    x: Int\n\nderive twice(value: Int) -> Int: value * 2\n\nderive classify(value: Int) -> String:\n    route value:\n        0: \"zero\"\n        otherwise: \"other\"\n";
        let out = format_v2(src).expect("format redesign forms");
        assert!(out.contains("archetype Point:"), "{out}");
        assert!(out.contains("derive twice(value: Int) -> Int:"), "{out}");
        assert!(out.contains("route value:"), "{out}");
    }

    #[test]
    fn redesigned_comments_use_hash_syntax() {
        let source =
            "# module note\n## Function docs\n#\n##\nderive answer() -> Int:\n    42\n";
        let output = format_v2(source).expect("format redesigned comments");
        assert!(output.contains("# module note\n"), "{output}");
        assert!(output.contains("## Function docs\n"), "{output}");
        assert!(output.contains("#\n"), "{output}");
        assert!(output.contains("##\n"), "{output}");
        assert!(!output.contains("# \n"), "{output}");
        assert!(!output.contains("///"), "{output}");
        assert_eq!(format_v2(&output).expect("reformat comments"), output);
    }

    #[test]
    fn legacy_module_docs_convert_to_stable_hash_comments() {
        let source = "//! module note\n\nmain():\n    println(\"ready\")\n";
        let output = format_v2(source).expect("format legacy module docs");
        assert_eq!(
            output,
            "# module note\nmain():\n    println(\"ready\")\n"
        );
        assert_eq!(format_v2(&output).expect("reformat module docs"), output);
    }

    #[test]
    fn async_shift_modifier_round_trips() {
        let source = "async shift synchronize():\n    1\n";
        let output = format_v2(source).expect("format async shift");
        assert!(output.contains("async shift synchronize():"), "{output}");
        assert_eq!(format_v2(&output).expect("reformat async shift"), output);
    }

    #[test]
    fn structured_concurrency_syntax_round_trips() {
        let source = "async shift synchronize():\n    task_group:\n        let upload: spawn upload_batch()\n        await upload?\n";
        let output = format_v2(source).expect("format task group");
        assert!(output.contains("task_group:"), "{output}");
        assert!(output.contains("let upload: spawn upload_batch()"), "{output}");
        assert!(output.contains("await upload?"), "{output}");
        assert_eq!(format_v2(&output).expect("reformat task group"), output);
    }

    #[test]
    fn ui_provider_roles_and_event_blocks_round_trip() {
        let source = r#"import @ui
model Counter:
    value: 0

pulse doubled(counter: Counter) -> Int:
    counter.value * 2

surface CounterView(counter: Counter):
    column(gap: Space.Large):
        text(value: "Value: {counter.value}")
        button(label: "Add"):
            on tap [&mut counter](_event):
                counter.value: counter.value + 1

bind CounterView(Counter):
    window(title: "Counter")
"#;
        let output = format_v2(source).expect("format UI provider forms");
        let output_again = format_v2(&output).expect("reformat UI provider forms");
        assert_eq!(output, output_again);
        assert!(output.contains("on tap [&mut counter](_event):"));
    }

    #[test]
    fn ui_keyed_rows_and_copy_captures_round_trip() {
        let source = r#"import @ui
archetype RowItem:
    id: String
model Tasks:
    selected_id: String <- ""
    items: List[RowItem] <- []
surface TaskView(tasks: Tasks):
    lazy_column():
        for item in tasks.items key item.id:
            row():
                button(label: "Select"):
                    on tap [&mut tasks, copy item.id as id](_event):
                        tasks.selected_id: id
bind TaskView(Tasks):
    window(title: "Tasks")
"#;
        let output = format_v2(source).expect("format keyed UI row");
        let output_again = format_v2(&output).expect("reformat keyed UI row");
        assert_eq!(output, output_again);
        assert!(output.contains("for item in tasks.items key item.id:"));
        assert!(output.contains("copy item.id as id"));
    }

    #[test]
    fn type_aliases_round_trip_without_losing_the_target() {
        let source = "alias UserId: Int\nalias Batch[T]: List[T]\n";
        let output = format_v2(source).expect("format type aliases");
        assert!(output.contains("alias UserId: Int"), "{output}");
        assert!(output.contains("alias Batch[T]: List[T]"), "{output}");
    }

    #[test]
    fn redesigned_generics_defaults_and_contracts_round_trip() {
        let source = "derive identity[T](value: T) -> T: value\n\
derive defaulted(value: Int <- 1) -> Int: value\n\
contract Show:\n    show(self: &Self) -> String\n\
archetype Point:\n    x: Int\n\
extend Point with Show:\n    show(self: &Point) -> String: \"point\"\n";
        let output = format_v2(source).expect("format redesigned signatures");
        assert!(output.contains("derive identity[T](value: T) -> T:"), "{output}");
        assert!(output.contains("value: Int <- 1"), "{output}");
        assert!(output.contains("contract Show:"), "{output}");
        assert!(output.contains("    show(self: &Self) -> String"), "{output}");
        assert!(output.contains("extend Point with Show:"), "{output}");
    }

    #[test]
    fn redesigned_constants_round_trip_with_inferred_or_explicit_types() {
        let source = "const ANSWER: Int <- 42\nconst VERSION: \"1.0\"\n";
        let output = format_v2(source).expect("format redesigned constants");
        assert!(output.contains("const ANSWER: Int <- 42"), "{output}");
        assert!(output.contains("const VERSION: \"1.0\""), "{output}");
    }

    #[test]
    fn redesign_named_state_payloads_round_trip() {
        let source = r#"state Region:
    Empty
    Point(x: Int, label: String)

derive make_point() -> Region:
    Region.Point(label: "home", x: 7)

derive point_x(region: Region) -> Int:
    route region:
        Region.Empty: 0
        Region.Point(label: _, x: value): value
"#;
        let out = format_v2(source).expect("format named state payloads");
        assert!(out.contains("Point(x: Int, label: String)"), "{out}");
        assert!(out.contains("Region.Point(label: \"home\", x: 7)"), "{out}");
        assert!(out.contains("Region.Point(label: _, x: value)"), "{out}");
    }

    #[test]
    fn redesign_references_and_explicit_closures_round_trip() {
        let source = "fn identity(value: &Int) -> &Int:\n    value\n\nfn build(base: Int):\n    let callback = \\[base](value: Int, var step: Int) => base + value + step\n\nfn raw(value: Int) -> *const Int:\n    unsafe:\n        &raw const value\n";
        let out = format_v2(source).expect("format references and explicit captures");
        assert!(out.contains("value: &Int) -> &Int"), "{out}");
        assert!(out.contains("\\[base](value: Int, var step: Int) =>"), "{out}");
        assert!(out.contains("&raw const value"), "{out}");
    }

    /// Gates hold on a representative snippet (the CLI suite covers
    /// the corpus + goldens end to end).
    #[test]
    fn v2_gates_hold_on_match_sample() {
        let src = "fn f(o: Option<Int>) -> Int:\n    match o:\n        Some(v):\n            v\n        None:\n            0\n";
        let out = format_v2(src).expect("format");
        assert_eq!(out, src.replace("Option<Int>", "Option[Int]"));
    }

    #[test]
    fn v2_refuses_tab_indent() {
        let err = format_v2("main():\n\tprintln(\"hi\")\n").unwrap_err();
        assert!(err.message.contains("tab"), "{}", err.message);
    }

    /// Regression: `export` prints exactly once with body indented
    /// (the strip-and-reindent defect dropped both).
    #[test]
    fn v2_export_single_keyword_and_indent() {
        let src = "export fn f() -> String:\n    \"hi\"\n";
        let out = format_v2(src).expect("format");
        assert_eq!(out, src);
    }

    #[test]
    fn v2_distinguishes_colon_updates_from_qualified_rhs_paths() {
        let legacy = "fn f():\n    var status: Int = 0\n    status = api::call()\n";
        let legacy_output = format_v2(legacy).expect("format legacy assignment");
        assert!(legacy_output.contains("status = api::call()"), "{legacy_output}");

        let redesigned = "derive f():\n    var status: Int <- 0\n    status: api::call()\n";
        let redesigned_output = format_v2(redesigned).expect("format redesigned update");
        assert!(redesigned_output.contains("status: api::call()"), "{redesigned_output}");
    }

    #[test]
    fn v2_does_not_join_redesigned_bindings_with_semicolons() {
        let source = "derive f(text: String):\n    let blue: hex_value(text[5]) * 16 + hex_value(text[6])\n    var alpha: Int <- 255\n";
        let output = format_v2(source).expect("format redesigned bindings");
        assert!(
            output.contains("    let blue: hex_value(text[5]) * 16 + hex_value(text[6])\n")
        );
        assert!(output.contains("    var alpha: Int <- 255\n"));
        assert!(!output.contains(';'), "{output}");
    }

    #[test]
    fn v2_keeps_redesigned_effect_statements_on_separate_lines() {
        let source = "shift main():\n    first()\n    if true:\n        second()\n        third()\n";
        let output = format_v2(source).expect("format redesigned effect body");
        assert!(output.contains("    first()\n    if true:\n"), "{output}");
        assert!(output.contains("        second()\n        third()\n"), "{output}");
        assert!(!output.contains(';'), "{output}");
    }

    #[test]
    fn v2_preserves_block_arms_containing_nested_routes() {
        let source = "derive nested(value: Int) -> Int:\n    route value:\n        0:\n            route value:\n                0: 1\n                otherwise: 2\n        otherwise: 3\n";
        let output = format_v2(source).expect("format nested route blocks");
        let output_again = format_v2(&output).expect("reformat nested route blocks");
        assert_eq!(output, output_again);
        assert!(output.contains("        0: {\n"), "{output}");
    }

    #[test]
    fn v2_preserves_extern_c_imports() {
        let src = "extern \"C\" fn native_probe(value: Int32) -> Int32\n\nmain():\n    let value = native_probe(1)\n";
        let out = format_v2(src).expect("format");
        assert_eq!(out, src);
    }

    #[test]
    fn v2_round_trips_defer_statements() {
        // Regression: the equivalence gate used to have no `Defer` arm and
        // reported every defer-containing program as a mismatch.
        let src = "fn f():\n    defer print(\"a\")\n    defer print(\"b\")\n    print(\"body\")\n";
        let out = format_v2(src).expect("format");
        assert_eq!(out, src);
    }

    #[test]
    fn v2_round_trips_pointer_cast_and_bitwise_syntax() {
        let src = "fn bitwise(value: Int) -> Int:\n    ~value & 3 | 2 ^ 1 << 2\n\nfn pointer() -> *const Int:\n    null\n\nfn cast(value: Int) -> Int32:\n    value as Int32\n";
        let out = format_v2(src).expect("format");
        assert_eq!(out, src);
    }

    #[test]
    fn v2_escapes_literal_braces_in_strings() {
        // Regression: a plain string literal containing braces was printed
        // with bare `{`/`}`, so it reparsed as string interpolation.
        let src = "fn f() -> String:\n    \"Clock \\{ now \\}\"\n";
        let out = format_v2(src).expect("format");
        assert_eq!(out, src);
    }

    #[test]
    fn v2_escapes_del_control_characters_in_strings_and_chars() {
        let src = "fn f() -> String:\n    \"\\u{7f}\"\n\nfn c() -> Char:\n    '\\u{7f}'\n";
        let out = format_v2(src).expect("format");
        assert_eq!(out, src);
    }
}
