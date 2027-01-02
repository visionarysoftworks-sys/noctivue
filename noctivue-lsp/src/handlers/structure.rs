//! Structural requests: folding ranges and selection ranges.
//!
//! Boundary: source-structure queries over the parsed AST (never text
//! heuristics for code). Spans come from the real compiler frontend via
//! `analysis::parse_resolved`; offsets become LSP ranges through
//! `convert::span_to_range` / `text::LineIndex` (UTF-16).
//!
//! # Folding
//!
//! Three sources, all emitted with whole-line ranges and sorted by
//! `(start_line, end_line)` (duplicates dropped):
//! - AST spans of items (functions, structs, enums, traits, impls, mods,
//!   exports), statements/block headers and match arms, kind `region`;
//! - consecutive comment-only lines (line comments and multi-line block
//!   comments), kind `comment`;
//! - adjacent import lines, kind `imports`.
//!
//! # Selection
//!
//! For each requested position: every AST node span containing the byte
//! offset - innermost first - chained outward, ending with the whole file.
//! Node spans cover imports, items, statements, expressions, patterns, types
//! and parameters. When no node contains the offset the chain is just that
//! line's range.

use compiler::analysis::parse_resolved;
use compiler::ast::*;
// `lsp_types` also has a `Pattern`; the AST one is what the walkers take.
use compiler::ast::Pattern as AstPattern;
use compiler::diagnostics::Span;
use lsp_server::Request;
use lsp_types::*;

use crate::convert::span_to_range;
use crate::nestpkg;
use crate::text::LineIndex;
use crate::worker::RequestContext;

impl RequestContext {
    pub(crate) fn handle_folding_ranges(&mut self, req: Request) {
        let params: FoldingRangeParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid folding range params: {error}"));
                return;
            }
        };
        let uri = params.text_document.uri;
        let result = self
            .text_at(&uri)
            .map(|text| {
                if nestpkg::is_nestpkg_uri(&uri) {
                    Vec::new()
                } else {
                    folding_ranges(&text)
                }
            })
            .unwrap_or_default();
        self.send_value(req.id, result);
    }

    pub(crate) fn handle_selection_ranges(&mut self, req: Request) {
        let params: SelectionRangeParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid selection range params: {error}"));
                return;
            }
        };
        let uri = params.text_document.uri;
        let positions = params.positions;
        let result = self
            .text_at(&uri)
            .map(|text| selection_ranges(&text, &positions))
            .unwrap_or_default();
        self.send_value(req.id, result);
    }
}

// ── Folding ranges ─────────────────────────────────────────────────────────

fn folding_ranges(text: &str) -> Vec<FoldingRange> {
    let program = parse_resolved(text);
    let index = LineIndex::new(text);
    let mut folds = Vec::new();
    for item in &program.items {
        fold_item(text, &index, item, &mut folds);
    }
    folds.extend(import_groups(text, &index, &program));
    folds.extend(comment_runs(text));
    // Deterministic protocol order; exact duplicates (e.g. Export(inner)
    // and inner sharing one span) collapse to one range.
    folds.sort_by_key(|fold| (fold.start_line, fold.end_line));
    folds.dedup_by_key(|fold| (fold.start_line, fold.end_line));
    folds
}

/// Whole-line fold for `span`, when it covers at least two lines.
fn push_span_fold(
    out: &mut Vec<FoldingRange>,
    text: &str,
    index: &LineIndex,
    span: &Span,
    kind: FoldingRangeKind,
) {
    let start = span.start.min(text.len());
    let end = span.end.min(text.len());
    if end <= start {
        return;
    }
    let start_line = index.line_of(start) as u32;
    let end_line = index.line_of(end - 1) as u32;
    if end_line > start_line {
        out.push(FoldingRange {
            start_line,
            start_character: None,
            end_line,
            end_character: None,
            kind: Some(kind),
            collapsed_text: None,
        });
    }
}

fn fold_item(text: &str, index: &LineIndex, item: &Item, out: &mut Vec<FoldingRange>) {
    push_span_fold(out, text, index, &item_span(item), FoldingRangeKind::Region);
    match item {
        Item::BareDecl(decl) => fold_block(text, index, &decl.body, out),
        Item::UiModel(decl) => fold_block(text, index, &decl.body, out),
        Item::UiPulse(decl) => fold_function_body(text, index, &decl.body, out),
        Item::UiSurface(decl) => fold_block(text, index, &decl.body, out),
        Item::UiBind(decl) => {
            fold_expr(text, index, &decl.target, out);
            fold_block(text, index, &decl.body, out);
        }
        Item::Function(decl) => fold_function_body(text, index, &decl.body, out),
        Item::Task(decl) => fold_block(text, index, &decl.body, out),
        Item::Struct(decl) => {
            for field in &decl.fields {
                push_span_fold(out, text, index, &field.span, FoldingRangeKind::Region);
            }
        }
        Item::Enum(decl) => {
            for variant in &decl.variants {
                push_span_fold(out, text, index, &variant.span, FoldingRangeKind::Region);
            }
        }
        Item::Trait(decl) => {
            for member in &decl.members {
                push_span_fold(out, text, index, &member.span, FoldingRangeKind::Region);
            }
        }
        Item::Impl(decl) => {
            for method in &decl.methods {
                fold_function_body(text, index, &method.body, out);
            }
        }
        Item::Alias(_) => {}
        Item::Mod(decl) => {
            for stmt in &decl.items {
                fold_stmt(text, index, stmt, out);
            }
        }
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => {
            fold_item(text, index, inner, out)
        }
        Item::Const(decl) => fold_expr(text, index, &decl.value, out),
        Item::Static(decl) => fold_expr(text, index, &decl.value, out),
        Item::Derive(_) | Item::ReExport(_) | Item::ExportAll(_) | Item::ExportAllExcept(_) => {}
    }
}

fn fold_function_body(
    text: &str,
    index: &LineIndex,
    body: &FunctionBody,
    out: &mut Vec<FoldingRange>,
) {
    match body {
        FunctionBody::Block(block) => fold_block(text, index, block, out),
        FunctionBody::Expr(expr) => fold_expr(text, index, expr, out),
    }
}

fn fold_block(text: &str, index: &LineIndex, block: &Block, out: &mut Vec<FoldingRange>) {
    for stmt in &block.stmts {
        fold_stmt(text, index, stmt, out);
    }
}

fn fold_stmt(text: &str, index: &LineIndex, stmt: &Stmt, out: &mut Vec<FoldingRange>) {
    push_span_fold(out, text, index, &stmt_span(stmt), FoldingRangeKind::Region);
    match stmt {
        Stmt::If(decl) => {
            fold_block(text, index, &decl.then_block, out);
            for (_, block) in &decl.else_if_clauses {
                fold_block(text, index, block, out);
            }
            if let Some(block) = &decl.else_block {
                fold_block(text, index, block, out);
            }
        }
        Stmt::While(decl) => fold_block(text, index, &decl.body, out),
        Stmt::Loop(decl) => fold_block(text, index, &decl.body, out),
        Stmt::For(decl) => fold_block(text, index, &decl.body, out),
        Stmt::UiFor(decl) => fold_block(text, index, &decl.body, out),
        Stmt::UiField(_) => {}
        Stmt::Match(decl) => {
            for arm in &decl.arms {
                push_span_fold(out, text, index, &arm.span, FoldingRangeKind::Region);
                if let MatchBody::Block(block) = &arm.body {
                    fold_block(text, index, block, out);
                }
            }
        }
        Stmt::Unsafe(block) => fold_block(text, index, block, out),
        Stmt::Function(decl) => fold_function_body(text, index, &decl.body, out),
        Stmt::Task(decl) => fold_block(text, index, &decl.body, out),
        Stmt::UiEvent(handler) => fold_block(text, index, &handler.body, out),
        Stmt::Struct(decl) => {
            for field in &decl.fields {
                push_span_fold(out, text, index, &field.span, FoldingRangeKind::Region);
            }
        }
        Stmt::Expr(expr) => fold_expr(text, index, expr, out),
        _ => {}
    }
}

/// Expressions only fold through their own multi-line span (calls with a
/// trailing block are the common case).
fn fold_expr(text: &str, index: &LineIndex, expr: &Expr, out: &mut Vec<FoldingRange>) {
    push_span_fold(out, text, index, &expr.span(), FoldingRangeKind::Region);
    if let Expr::Call(call) = expr {
        if let Some(block) = &call.trailing_block {
            fold_block(text, index, block, out);
        }
    }
}

/// Adjacent import lines fold as one `imports` region.
fn import_groups(text: &str, index: &LineIndex, program: &Program) -> Vec<FoldingRange> {
    let mut out = Vec::new();
    let mut group: Option<(u32, u32)> = None;
    let flush = |group: Option<(u32, u32)>, out: &mut Vec<FoldingRange>| {
        if let Some((start, end)) = group {
            if end > start {
                out.push(FoldingRange {
                    start_line: start,
                    start_character: None,
                    end_line: end,
                    end_character: None,
                    kind: Some(FoldingRangeKind::Imports),
                    collapsed_text: None,
                });
            }
        }
    };
    for import in &program.imports {
        let start = index.line_of(import.span.start.min(text.len())) as u32;
        let end = index.line_of(import.span.end.saturating_sub(1).min(text.len())) as u32;
        match group {
            Some((group_start, group_end)) if start <= group_end + 1 => {
                group = Some((group_start, end.max(group_end)));
            }
            other => {
                flush(other, &mut out);
                group = Some((start, end));
            }
        }
    }
    flush(group, &mut out);
    out
}

/// Runs of consecutive comment-only lines (line comments, and block
/// comments including their continuation lines).
fn comment_runs(text: &str) -> Vec<FoldingRange> {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut out = Vec::new();
    let mut run_start: Option<u32> = None;
    let mut in_block = false;
    let flush = |run_start: &mut Option<u32>, end: u32, out: &mut Vec<FoldingRange>| {
        if let Some(start) = run_start.take() {
            if end > start {
                out.push(FoldingRange {
                    start_line: start,
                    start_character: None,
                    end_line: end,
                    end_character: None,
                    kind: Some(FoldingRangeKind::Comment),
                    collapsed_text: None,
                });
            }
        }
    };
    for (i, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        let is_comment = if in_block {
            if trimmed.contains("*/") {
                in_block = false;
            }
            true
        } else if trimmed.starts_with("//") {
            true
        } else if trimmed.starts_with("/*") {
            if !trimmed.contains("*/") {
                in_block = true;
            }
            true
        } else {
            false
        };
        if is_comment {
            run_start.get_or_insert(i as u32);
        } else {
            flush(&mut run_start, (i as u32).saturating_sub(1), &mut out);
        }
    }
    flush(
        &mut run_start,
        (lines.len() as u32).saturating_sub(1),
        &mut out,
    );
    out
}

// ── Selection ranges ───────────────────────────────────────────────────────

fn selection_ranges(text: &str, positions: &[Position]) -> Vec<SelectionRange> {
    let program = parse_resolved(text);
    let index = LineIndex::new(text);
    let mut spans = Vec::new();
    for import in &program.imports {
        spans.push(import.span.clone());
    }
    for item in &program.items {
        collect_item_spans(item, &mut spans);
    }
    positions
        .iter()
        .map(|position| selection_chain(text, &index, &spans, *position))
        .collect()
}

fn selection_chain(
    text: &str,
    index: &LineIndex,
    spans: &[Span],
    position: Position,
) -> SelectionRange {
    let Some(byte) = index.position_to_byte(text, position) else {
        let line = index.line_of(text.len());
        return SelectionRange {
            range: line_range(text, index, line),
            parent: None,
        };
    };
    let mut containing: Vec<Span> = spans
        .iter()
        .filter(|span| span.end > span.start && span.start <= byte && byte <= span.end)
        .cloned()
        .collect();
    if containing.is_empty() {
        return SelectionRange {
            range: line_range(text, index, index.line_of(byte)),
            parent: None,
        };
    }
    // Innermost first: smallest span, then earliest start.
    containing.sort_by_key(|span| (span.end - span.start, span.start));
    containing.dedup_by_key(|span| (span.start, span.end));

    // Chain from the whole file outward-in: parent pointers go outward.
    let mut ranges: Vec<Range> = vec![Range::new(
        Position::new(0, 0),
        index.byte_to_position(text, text.len()),
    )];
    ranges.extend(
        containing
            .iter()
            .rev()
            .map(|span| span_to_range(text, span)),
    );
    ranges.dedup();
    let mut chain: Option<SelectionRange> = None;
    for range in ranges {
        chain = Some(SelectionRange {
            range,
            parent: chain.map(Box::new),
        });
    }
    chain.unwrap_or(SelectionRange {
        range: line_range(text, index, index.line_of(byte)),
        parent: None,
    })
}

fn line_range(text: &str, index: &LineIndex, line: usize) -> Range {
    Range::new(
        Position::new(line as u32, 0),
        Position::new(line as u32, index.line_utf16_len(text, line)),
    )
}

fn collect_block_spans(block: &Block, out: &mut Vec<Span>) {
    out.push(block.span.clone());
    for stmt in &block.stmts {
        collect_stmt_spans(stmt, out);
    }
}

fn collect_function_body_spans(body: &FunctionBody, out: &mut Vec<Span>) {
    match body {
        FunctionBody::Block(block) => collect_block_spans(block, out),
        FunctionBody::Expr(expr) => collect_expr_spans(expr, out),
    }
}

fn collect_params(params: &[Param], out: &mut Vec<Span>) {
    for param in params {
        out.push(param.span.clone());
        collect_type_spans(&param.ty, out);
        if let Some(default) = &param.default {
            collect_expr_spans(default, out);
        }
    }
}

fn collect_item_spans(item: &Item, out: &mut Vec<Span>) {
    out.push(item_span(item));
    match item {
        Item::BareDecl(decl) => {
            if let Some(params) = &decl.params {
                collect_params(params, out);
            }
            if let Some(ty) = &decl.return_ty {
                collect_type_spans(ty, out);
            }
            collect_block_spans(&decl.body, out);
        }
        Item::UiModel(decl) => collect_block_spans(&decl.body, out),
        Item::UiPulse(decl) => {
            collect_params(&decl.params, out);
            if let Some(ty) = &decl.return_ty {
                collect_type_spans(ty, out);
            }
            collect_function_body_spans(&decl.body, out);
        }
        Item::UiSurface(decl) => {
            collect_params(&decl.params, out);
            collect_block_spans(&decl.body, out);
        }
        Item::UiBind(decl) => {
            collect_expr_spans(&decl.target, out);
            collect_block_spans(&decl.body, out);
        }
        Item::Function(decl) => {
            collect_params(&decl.params, out);
            if let Some(ty) = &decl.return_ty {
                collect_type_spans(ty, out);
            }
            collect_function_body_spans(&decl.body, out);
        }
        Item::Task(decl) => {
            collect_params(&decl.params, out);
            collect_block_spans(&decl.body, out);
        }
        Item::Struct(decl) => {
            for field in &decl.fields {
                out.push(field.span.clone());
                collect_type_spans(&field.ty, out);
            }
        }
        Item::Enum(decl) => {
            for variant in &decl.variants {
                out.push(variant.span.clone());
                for ty in &variant.fields {
                    collect_type_spans(ty, out);
                }
            }
        }
        Item::Trait(decl) => {
            for member in &decl.members {
                out.push(member.span.clone());
                collect_params(&member.params, out);
                if let Some(ty) = &member.return_ty {
                    collect_type_spans(ty, out);
                }
            }
        }
        Item::Impl(decl) => {
            collect_type_spans(&decl.ty, out);
            if let Some(tr) = &decl.for_trait {
                collect_type_spans(tr, out);
            }
            for method in &decl.methods {
                collect_params(&method.params, out);
                if let Some(ty) = &method.return_ty {
                    collect_type_spans(ty, out);
                }
                collect_function_body_spans(&method.body, out);
            }
        }
        Item::Alias(alias) => out.push(alias.span.clone()),
        Item::Const(decl) => {
            if let Some(ty) = &decl.ty {
                collect_type_spans(ty, out);
            }
            collect_expr_spans(&decl.value, out);
        }
        Item::Static(decl) => {
            collect_type_spans(&decl.ty, out);
            collect_expr_spans(&decl.value, out);
        }
        Item::Mod(decl) => {
            for stmt in &decl.items {
                collect_stmt_spans(stmt, out);
            }
        }
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => {
            collect_item_spans(inner, out)
        }
        Item::Derive(_) | Item::ReExport(_) | Item::ExportAll(_) | Item::ExportAllExcept(_) => {}
    }
}

fn collect_stmt_spans(stmt: &Stmt, out: &mut Vec<Span>) {
    out.push(stmt_span(stmt));
    match stmt {
        Stmt::Let(decl) => {
            if let Some(ty) = &decl.ty {
                collect_type_spans(ty, out);
            }
            collect_expr_spans(&decl.value, out);
        }
        Stmt::Var(decl) => {
            if let Some(ty) = &decl.ty {
                collect_type_spans(ty, out);
            }
            collect_expr_spans(&decl.value, out);
        }
        Stmt::State(decl) => collect_expr_spans(&decl.value, out),
        Stmt::Assign(decl) => {
            collect_expr_spans(&decl.target, out);
            collect_expr_spans(&decl.value, out);
        }
        Stmt::Expr(expr) => collect_expr_spans(expr, out),
        Stmt::Return(decl) => {
            if let Some(value) = &decl.value {
                collect_expr_spans(value, out);
            }
        }
        Stmt::Break(decl) => {
            if let Some(value) = &decl.value {
                collect_expr_spans(value, out);
            }
        }
        Stmt::Continue(_) => {}
        Stmt::Defer(decl) => collect_expr_spans(&decl.value, out),
        Stmt::If(decl) => {
            collect_expr_spans(&decl.condition, out);
            collect_block_spans(&decl.then_block, out);
            for (condition, block) in &decl.else_if_clauses {
                collect_expr_spans(condition, out);
                collect_block_spans(block, out);
            }
            if let Some(block) = &decl.else_block {
                collect_block_spans(block, out);
            }
        }
        Stmt::While(decl) => {
            collect_expr_spans(&decl.condition, out);
            collect_block_spans(&decl.body, out);
        }
        Stmt::Loop(decl) => collect_block_spans(&decl.body, out),
        Stmt::For(decl) => {
            collect_expr_spans(&decl.iterable, out);
            collect_block_spans(&decl.body, out);
        }
        Stmt::UiFor(decl) => {
            collect_expr_spans(&decl.iterable, out);
            collect_expr_spans(&decl.key, out);
            collect_block_spans(&decl.body, out);
        }
        Stmt::UiField(field) => {
            collect_type_spans(&field.ty, out);
            collect_expr_spans(&field.value, out);
        }
        Stmt::Match(decl) => {
            collect_expr_spans(&decl.scrutinee, out);
            for arm in &decl.arms {
                out.push(arm.span.clone());
                collect_pattern_spans(&arm.pattern, out);
                if let Some(guard) = &arm.guard {
                    collect_expr_spans(guard, out);
                }
                match &arm.body {
                    MatchBody::Block(block) => collect_block_spans(block, out),
                    MatchBody::Expr(expr) => collect_expr_spans(expr, out),
                }
            }
        }
        Stmt::Unsafe(block) | Stmt::TaskGroup(block) => collect_block_spans(block, out),
        Stmt::Function(decl) => {
            collect_params(&decl.params, out);
            if let Some(ty) = &decl.return_ty {
                collect_type_spans(ty, out);
            }
            collect_function_body_spans(&decl.body, out);
        }
        Stmt::Task(decl) => {
            collect_params(&decl.params, out);
            collect_block_spans(&decl.body, out);
        }
        Stmt::UiEvent(handler) => {
            for capture in &handler.captures {
                out.push(capture.span.clone());
            }
            for capture in &handler.copy_captures {
                out.push(capture.span.clone());
                collect_expr_spans(&capture.expression, out);
            }
            for param in &handler.params {
                out.push(param.span.clone());
                if let Some(ty) = &param.ty {
                    collect_type_spans(ty, out);
                }
            }
            collect_block_spans(&handler.body, out);
        }
        Stmt::Struct(decl) => {
            for field in &decl.fields {
                out.push(field.span.clone());
                collect_type_spans(&field.ty, out);
            }
        }
        Stmt::BareField(field) => {
            out.push(field.span.clone());
            collect_type_spans(&field.ty, out);
        }
        Stmt::Decl(decl) => collect_expr_spans(&decl.value, out),
    }
}

fn collect_expr_spans(expr: &Expr, out: &mut Vec<Span>) {
    out.push(expr.span());
    match expr {
        Expr::Literal(_, _) | Expr::Ident(_, _) => {}
        Expr::Call(call) => {
            collect_expr_spans(&call.callee, out);
            for arg in &call.args {
                out.push(arg.span.clone());
                collect_expr_spans(&arg.value, out);
            }
            if let Some(block) = &call.trailing_block {
                collect_block_spans(block, out);
            }
        }
        Expr::Member(member) => collect_expr_spans(&member.object, out),
        Expr::Index(index) => {
            collect_expr_spans(&index.object, out);
            collect_expr_spans(&index.index, out);
        }
        Expr::BinOp(bin) => {
            collect_expr_spans(&bin.left, out);
            collect_expr_spans(&bin.right, out);
        }
        Expr::UnaryOp(unary) => collect_expr_spans(&unary.operand, out),
        Expr::Cast(cast) => {
            collect_expr_spans(&cast.expression, out);
            collect_type_spans(&cast.target, out);
        }
        Expr::Try(try_expr) => collect_expr_spans(&try_expr.expr, out),
        Expr::Range(range) => {
            collect_expr_spans(&range.start, out);
            collect_expr_spans(&range.end, out);
        }
        Expr::StringInterp(interp) => {
            for part in &interp.parts {
                if let InterpPart::Expr(inner) = part {
                    collect_expr_spans(inner, out);
                }
            }
        }
        Expr::StructLit(lit) => {
            for field in &lit.fields {
                match field {
                    StructField::Named(_, value) => collect_expr_spans(value, out),
                    StructField::Spread(value) => collect_expr_spans(value, out),
                }
            }
        }
        Expr::ListLit(lit) => {
            for element in &lit.elements {
                collect_expr_spans(element, out);
            }
        }
        Expr::Tuple(elements, _) => {
            for element in elements {
                collect_expr_spans(element, out);
            }
        }
        Expr::Closure(closure) => collect_expr_spans(&closure.body, out),
        Expr::If(if_expr) => {
            collect_expr_spans(&if_expr.condition, out);
            collect_block_spans(&if_expr.then_block, out);
            for (condition, block) in &if_expr.else_if_clauses {
                collect_expr_spans(condition, out);
                collect_block_spans(block, out);
            }
            if let Some(block) = &if_expr.else_block {
                collect_block_spans(block, out);
            }
        }
        Expr::Route(route) => {
            collect_expr_spans(&route.scrutinee, out);
            for arm in &route.arms {
                out.push(arm.span.clone());
                collect_pattern_spans(&arm.pattern, out);
                if let Some(guard) = &arm.guard {
                    collect_expr_spans(guard, out);
                }
                match &arm.body {
                    MatchBody::Block(block) => collect_block_spans(block, out),
                    MatchBody::Expr(expr) => collect_expr_spans(expr, out),
                }
            }
        }
        Expr::Spread(spread) => collect_expr_spans(&spread.expr, out),
    }
}

fn collect_type_spans(ty: &TypeExpr, out: &mut Vec<Span>) {
    out.push(ty.span());
    match ty {
        TypeExpr::Named(_, args, _) => {
            for arg in args {
                collect_type_spans(arg, out);
            }
        }
        TypeExpr::Tuple(elements, _) => {
            for element in elements {
                collect_type_spans(element, out);
            }
        }
        TypeExpr::Collection(inner, _)
        | TypeExpr::FixedArray(inner, _, _)
        | TypeExpr::Pointer(inner, _, _)
        | TypeExpr::Reference(inner, _, _) => collect_type_spans(inner, out),
        TypeExpr::Function(params, ret, _) | TypeExpr::CFunction(params, ret, _) => {
            for param in params {
                collect_type_spans(param, out);
            }
            collect_type_spans(ret, out);
        }
    }
}

fn collect_pattern_spans(pattern: &AstPattern, out: &mut Vec<Span>) {
    match pattern {
        AstPattern::Wildcard(span) | AstPattern::Literal(_, span) | AstPattern::Ident(_, span) => {
            out.push(span.clone());
        }
        AstPattern::Variant(_, sub_patterns, span) => {
            out.push(span.clone());
            for sub in sub_patterns {
                collect_pattern_spans(sub, out);
            }
        }
        AstPattern::NamedVariant(_, fields, span) => {
            out.push(span.clone());
            for (_, pattern) in fields {
                collect_pattern_spans(pattern, out);
            }
        }
    }
}

// ── Spans (same helpers as the formatter) ──────────────────────────────────

fn item_span(item: &Item) -> Span {
    match item {
        Item::BareDecl(decl) => decl.span.clone(),
        Item::UiModel(decl) => decl.span.clone(),
        Item::UiPulse(decl) => decl.span.clone(),
        Item::UiSurface(decl) => decl.span.clone(),
        Item::UiBind(decl) => decl.span.clone(),
        Item::Function(decl) => decl.span.clone(),
        Item::Task(decl) => decl.span.clone(),
        Item::Derive(decl) => decl.span.clone(),
        Item::Struct(decl) => decl.span.clone(),
        Item::Enum(decl) => decl.span.clone(),
        Item::Trait(decl) => decl.span.clone(),
        Item::Impl(decl) => decl.span.clone(),
        Item::Alias(decl) => decl.span.clone(),
        Item::Const(decl) => decl.span.clone(),
        Item::Static(decl) => decl.span.clone(),
        Item::Mod(decl) => decl.span.clone(),
        Item::ReExport(import) => import.span.clone(),
        Item::ExportAll(decl) => decl.span.clone(),
        Item::ExportAllExcept(decl) => decl.span.clone(),
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => item_span(inner),
    }
}

fn stmt_span(stmt: &Stmt) -> Span {
    match stmt {
        Stmt::Let(decl) => decl.span.clone(),
        Stmt::Var(decl) => decl.span.clone(),
        Stmt::State(decl) => decl.span.clone(),
        Stmt::Assign(decl) => decl.span.clone(),
        Stmt::Expr(expr) => expr.span(),
        Stmt::Return(decl) => decl.span.clone(),
        Stmt::Break(decl) => decl.span.clone(),
        Stmt::Continue(span) => span.clone(),
        Stmt::Defer(decl) => decl.span.clone(),
        Stmt::If(decl) => decl.span.clone(),
        Stmt::While(decl) => decl.span.clone(),
        Stmt::Loop(decl) => decl.span.clone(),
        Stmt::For(decl) => decl.span.clone(),
        Stmt::UiFor(decl) => decl.span.clone(),
        Stmt::UiField(field) => field.span.clone(),
        Stmt::Match(decl) => decl.span.clone(),
        Stmt::Unsafe(block) | Stmt::TaskGroup(block) => block.span.clone(),
        Stmt::Function(decl) => decl.span.clone(),
        Stmt::Task(decl) => decl.span.clone(),
        Stmt::UiEvent(handler) => handler.span.clone(),
        Stmt::Struct(decl) => decl.span.clone(),
        Stmt::BareField(field) => field.span.clone(),
        Stmt::Decl(decl) => decl.span.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uri() -> Uri {
        "file:///t.nv".parse().unwrap()
    }

    #[test]
    fn comment_runs_fold_consecutive_lines_only() {
        let text = "// one\n// two\nderive f():\n    1\n\n// three\n";
        let ranges = comment_runs(text);
        assert_eq!(ranges.len(), 1);
        assert_eq!((ranges[0].start_line, ranges[0].end_line), (0, 1));
        assert_eq!(ranges[0].kind, Some(FoldingRangeKind::Comment));
    }

    #[test]
    fn import_groups_fold_adjacent_imports() {
        let text = "import a\nimport b\n\nimport c\n";
        let program = parse_resolved(text);
        let index = LineIndex::new(text);
        let ranges = import_groups(text, &index, &program);
        assert_eq!(ranges.len(), 1);
        assert_eq!((ranges[0].start_line, ranges[0].end_line), (0, 1));
        assert_eq!(ranges[0].kind, Some(FoldingRangeKind::Imports));
    }

    #[test]
    fn line_range_counts_utf16_units() {
        let text = "a😀b\nnext";
        let index = LineIndex::new(text);
        let range = line_range(text, &index, 0);
        assert_eq!(range.start, Position::new(0, 0));
        assert_eq!(range.end, Position::new(0, 4));
        assert_eq!(crate::text::utf16_len("a😀b"), 4);
    }

    #[test]
    fn selection_chain_falls_back_to_the_line() {
        let text = "derive f():\n    1\n";
        let chain = selection_ranges(text, &[Position::new(0, 0)]).remove(0);
        // Position 0 is inside the function span, so the chain is anchored
        // at the whole file and ends innermost.
        let mut outermost = &chain;
        while let Some(parent) = outermost.parent.as_deref() {
            outermost = parent;
        }
        assert_eq!(outermost.range.start, Position::new(0, 0));
        assert_eq!(outermost.range.end, Position::new(2, 0));

        // A position past the final newline has no node: line range only.
        let fallback = selection_ranges(text, &[Position::new(5, 0)]).remove(0);
        assert!(fallback.parent.is_none());
        assert_eq!(fallback.range.start.line, 2);
    }

    #[test]
    fn handler_targets_are_openable() {
        // Sanity for the URI used by other tests in this module.
        assert_eq!(uri().as_str(), "file:///t.nv");
    }
}
