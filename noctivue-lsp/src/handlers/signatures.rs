//! Signature help (`textDocument/signatureHelp`).
//!
//! # Semantics
//!
//! The innermost call expression containing the cursor is found in the
//! resolved AST (smallest span wins). Its callee name is resolved to a
//! declaration - same file first (functions, tasks, bare declarations, trait
//! members, impl methods), then the workspace index's import closure - and
//! the signature label `name(a: T, b: U) -> R` is built from it. The active
//! parameter is the number of top-level commas between the call's `(` and the
//! cursor: commas nested in `()`, `[]`, `{}` and inside strings/chars or
//! comments do not count.
//!
//! When the call cannot be found in the AST (incomplete text while typing) or
//! the callee is unknown to both the file and the index, the small builtin
//! table below keeps answering for `print`, `println` and `assert`.

use compiler::analysis::AnalysisResult;
use compiler::ast::{self, CallExpr, Expr, FunctionSig, Item, Param, Program, TypeExpr};
use lsp_server::Request;
use lsp_types::*;

use crate::convert::uri_to_fs_path;
use crate::handlers::ast_util::{self, AstVisitor};
use crate::text::LineIndex;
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
        let position = params.text_document_position_params.position;
        let text = self.text_at(&uri).unwrap_or_default();
        let result = self
            .cached_analysis(&uri)
            .and_then(|analysis| signature_help_for(self, &uri, &analysis, position))
            .or_else(|| builtin_signature_help(&text, position));
        self.send_value(req.id, result);
    }
}

/// A resolved callable signature, protocol-neutral.
struct ResolvedSignature {
    label: String,
    parameters: Vec<ParameterInformation>,
    documentation: Option<Documentation>,
}

fn signature_help_for(
    context: &RequestContext,
    uri: &Uri,
    analysis: &AnalysisResult,
    position: Position,
) -> Option<SignatureHelp> {
    let text = &analysis.source;
    let offset = LineIndex::new(text).position_to_byte(text, position)?;
    let call = innermost_call(&analysis.resolved, offset)?;
    let callee = callee_name(&call.callee)?;
    let open = open_paren_offset(text, &call).or_else(|| nearest_open_paren(text, offset))?;
    let active = active_parameter(text, open, offset);
    let signature = resolve_signature(context, uri, &analysis.resolved, text, &callee)?;
    let active = active.min(signature.parameters.len().saturating_sub(1)) as u32;
    Some(SignatureHelp {
        signatures: vec![SignatureInformation {
            label: signature.label,
            documentation: signature.documentation,
            parameters: Some(signature.parameters),
            active_parameter: Some(active),
        }],
        active_signature: Some(0),
        active_parameter: Some(active),
    })
}

// ── AST call lookup ────────────────────────────────────────────────────────

struct CallFinder {
    offset: usize,
    best: Option<(usize, CallExpr)>,
}

impl AstVisitor for CallFinder {
    fn expr(&mut self, expr: &Expr) {
        if let Expr::Call(call) = expr {
            if call.span.start <= self.offset
                && self.offset <= call.span.end
                && self
                    .best
                    .as_ref()
                    .is_none_or(|(start, _)| call.span.start >= *start)
            {
                self.best = Some((call.span.start, call.clone()));
            }
        }
    }
}

/// Innermost (greatest start) call expression whose span contains `offset`.
fn innermost_call(program: &Program, offset: usize) -> Option<CallExpr> {
    let mut finder = CallFinder { offset, best: None };
    ast_util::visit_program(program, &mut finder);
    finder.best.map(|(_, call)| call)
}

fn callee_name(callee: &Expr) -> Option<String> {
    match callee {
        Expr::Ident(name, _) => Some(name.clone()),
        Expr::Member(member) => Some(member.field.clone()),
        _ => None,
    }
}

/// The `(` that opens the call's argument list: the first one after the
/// callee inside the call span.
fn open_paren_offset(text: &str, call: &CallExpr) -> Option<usize> {
    let callee_end = call.callee.span().end.min(text.len());
    let call_end = call.span.end.min(text.len()).max(callee_end);
    text[callee_end..call_end].find('(').map(|i| callee_end + i)
}

/// Nearest unclosed `(` before `offset` (incomplete calls).
fn nearest_open_paren(text: &str, offset: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (i, ch) in text[..offset.min(text.len())].char_indices().rev() {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' => {
                if depth == 0 {
                    return (ch == '(').then_some(i);
                }
                depth -= 1;
            }
            _ => {}
        }
    }
    None
}

/// Number of top-level commas between `open` and `offset` (see the module
/// docs for what is ignored).
// The escape handling consumes the following char, so the scanner stays a
// `while let` over the char iterator instead of a `for`.
#[allow(clippy::while_let_on_iterator)]
fn active_parameter(text: &str, open: usize, offset: usize) -> usize {
    let end = offset.min(text.len());
    if open >= end {
        return 0;
    }
    let mut depth = 0i32;
    let mut commas = 0usize;
    let mut chars = text[open + 1..end].char_indices();
    while let Some((_, ch)) = chars.next() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => commas += 1,
            '"' | '\'' => {
                let quote = ch;
                while let Some((_, c)) = chars.next() {
                    match c {
                        '\\' => {
                            chars.next();
                        }
                        c if c == quote => break,
                        _ => {}
                    }
                }
            }
            '/' => match chars.clone().next() {
                Some((_, '/')) => {
                    while let Some((_, c)) = chars.next() {
                        if c == '\n' {
                            break;
                        }
                    }
                }
                Some((_, '*')) => {
                    chars.next();
                    let mut previous = '\0';
                    while let Some((_, c)) = chars.next() {
                        if previous == '*' && c == '/' {
                            break;
                        }
                        previous = c;
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
    commas
}

// ── Declaration lookup ────────────────────────────────────────────────────

fn resolve_signature(
    context: &RequestContext,
    uri: &Uri,
    program: &Program,
    source: &str,
    callee: &str,
) -> Option<ResolvedSignature> {
    if let Some(signature) = same_file_signature(program, source, callee) {
        return Some(signature);
    }
    // The index through the file's import closure: the target may live in
    // another package entirely.
    let from = uri_to_fs_path(uri.as_str())?;
    for symbol in context.index_definitions(callee, &from)? {
        if let Some(signature) = signature_from_index_symbol(&symbol) {
            return Some(signature);
        }
    }
    None
}

fn same_file_signature(program: &Program, source: &str, callee: &str) -> Option<ResolvedSignature> {
    for item in &program.items {
        match unexport(item) {
            Item::Function(decl) if decl.name == callee => {
                return Some(from_params(
                    &decl.name,
                    &decl.params,
                    decl.return_ty.as_ref(),
                    documentation_for(source, decl.span.start),
                ))
            }
            Item::Task(decl) if decl.name == callee => {
                return Some(from_params(
                    &decl.name,
                    &decl.params,
                    None,
                    documentation_for(source, decl.span.start),
                ))
            }
            Item::BareDecl(decl) if decl.name == callee => {
                if let Some(params) = &decl.params {
                    return Some(from_params(
                        &decl.name,
                        params,
                        decl.return_ty.as_ref(),
                        documentation_for(source, decl.span.start),
                    ));
                }
            }
            Item::Trait(decl) => {
                for member in &decl.members {
                    if member.name == callee {
                        return Some(from_sig(
                            member,
                            documentation_for(source, member.span.start),
                        ));
                    }
                }
            }
            Item::Impl(block) => {
                for method in &block.methods {
                    if method.name == callee {
                        return Some(from_params(
                            &method.name,
                            &method.params,
                            method.return_ty.as_ref(),
                            documentation_for(source, method.span.start),
                        ));
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn unexport(item: &Item) -> &Item {
    match item {
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => unexport(inner),
        other => other,
    }
}

fn documentation_for(source: &str, start: usize) -> Option<Documentation> {
    compiler::analysis::doc_comment_for(source, start).map(Documentation::String)
}

fn from_params(
    name: &str,
    params: &[Param],
    return_ty: Option<&TypeExpr>,
    documentation: Option<Documentation>,
) -> ResolvedSignature {
    let rendered: Vec<String> = params
        .iter()
        .map(|param| format!("{}: {}", param.name, ast::type_expr_to_string(&param.ty)))
        .collect();
    let mut label = format!("{name}({})", rendered.join(", "));
    if let Some(ty) = return_ty {
        label.push_str(" -> ");
        label.push_str(&ast::type_expr_to_string(ty));
    }
    ResolvedSignature {
        label,
        parameters: rendered.into_iter().map(parameter).collect(),
        documentation,
    }
}

fn from_sig(member: &FunctionSig, documentation: Option<Documentation>) -> ResolvedSignature {
    from_params(
        &member.name,
        &member.params,
        member.return_ty.as_ref(),
        documentation,
    )
}

fn parameter(label: String) -> ParameterInformation {
    ParameterInformation {
        label: ParameterLabel::Simple(label),
        documentation: None,
    }
}

/// Index symbol → call signature, from its recorded one-line rendering
/// (`derive double(value: Int) -> Int`).
fn signature_from_index_symbol(symbol: &noct_index::Symbol) -> Option<ResolvedSignature> {
    if !matches!(
        symbol.kind,
        noct_index::SymbolKind::Function
            | noct_index::SymbolKind::Method
            | noct_index::SymbolKind::Task
            | noct_index::SymbolKind::Other
    ) {
        return None;
    }
    let signature = symbol.signature.trim();
    let signature = ["derive ", "shift ", "pulse ", "surface ", "task ", "fn "]
        .iter()
        .find_map(|prefix| signature.strip_prefix(prefix))
        .unwrap_or(signature);
    let open = signature.find('(')?;
    let close = matching_paren(signature, open)?;
    if close < open {
        return None;
    }
    let parameters = ast_util::split_top_level(&signature[open + 1..close], ',')
        .into_iter()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| parameter(part.to_string()))
        .collect();
    Some(ResolvedSignature {
        label: signature.to_string(),
        parameters,
        documentation: symbol.doc.clone().map(Documentation::String),
    })
}

/// Byte index of the `)` closing the `(` at `open`.
fn matching_paren(text: &str, open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (i, ch) in text.char_indices().skip(open) {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

// ── Builtin fallback ──────────────────────────────────────────────────────

/// Builtin callables, kept as the fallback when the callee is unknown to the
/// file and the index (e.g. unresolved text mid-typing).
fn builtin_signature_help(text: &str, position: Position) -> Option<SignatureHelp> {
    let offset = LineIndex::new(text).position_to_byte(text, position)?;
    let open = nearest_open_paren(text, offset)?;
    let before = &text[..open];
    let name_start = before
        .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
        .map(|i| i + 1)
        .unwrap_or(0);
    let name = &before[name_start..];
    let (label, documentation) = match name {
        "print" => ("print(value: String)", "Prints without a trailing newline."),
        "println" => ("println(value: String)", "Prints with a trailing newline."),
        "assert" => (
            "assert(condition: Bool, message: String)",
            "Panics when condition is false.",
        ),
        _ => return None,
    };
    let open_paren = label.find('(')?;
    let close = matching_paren(label, open_paren)?;
    let parameters: Vec<ParameterInformation> =
        ast_util::split_top_level(&label[open_paren + 1..close], ',')
            .into_iter()
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| parameter(part.to_string()))
            .collect();
    let active =
        (active_parameter(text, open, offset).min(parameters.len().saturating_sub(1))) as u32;
    Some(SignatureHelp {
        signatures: vec![SignatureInformation {
            label: label.to_string(),
            documentation: Some(Documentation::String(documentation.to_string())),
            parameters: Some(parameters),
            active_parameter: Some(active),
        }],
        active_signature: Some(0),
        active_parameter: Some(active),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_parameter_counts_top_level_commas_only() {
        let open = 1; // the `(` after `f`
        assert_eq!(active_parameter("f(a, b, c", open, 10), 2);
        // Nested commas do not count.
        assert_eq!(active_parameter("f(a, g(1, 2), b", open, 15), 2);
        // Commas inside strings do not count.
        assert_eq!(active_parameter("f(\"x,y\", b", open, 10), 1);
        // Commas inside [] and {} do not count.
        assert_eq!(active_parameter("f([1, 2], {3: 4}, b", open, 20), 2);
    }

    #[test]
    fn nearest_open_paren_skips_closed_calls() {
        let text = "outer(inner(1), ";
        assert_eq!(nearest_open_paren(text, text.len()), Some(5));
        let text = "outer(inner(1))";
        assert_eq!(nearest_open_paren(text, text.len()), None);
    }

    #[test]
    fn indexed_redesigned_roles_are_hidden_from_call_signature_labels() {
        let symbol = noct_index::Symbol {
            name: "answer".to_string(),
            kind: noct_index::SymbolKind::Function,
            path: std::path::PathBuf::new(),
            span: compiler::diagnostics::Span { start: 0, end: 0 },
            container: None,
            signature: "derive answer(value: Int) -> Int".to_string(),
            exported: true,
            doc: None,
        };
        let signature = signature_from_index_symbol(&symbol).expect("indexed signature");
        assert_eq!(signature.label, "answer(value: Int) -> Int");
        assert_eq!(signature.parameters.len(), 1);
    }
}
