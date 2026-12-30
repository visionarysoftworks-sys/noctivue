//! Native-mode ownership and safe-borrow checking.

use std::collections::{HashMap, HashSet};

use crate::diagnostics::{Diagnostic, DiagnosticSink, Span, Suggestion};
use crate::hir::items::{Function, Module, TypedExpr, TypedExprKind, TypedStmt, TypedStmtKind};
use crate::hir::types::{Mode, Ty};

const E_USE_AFTER_MOVE: &str = "E0310";
const E_BORROW_CONFLICT: &str = "E0311";
const E_MOVE_WHILE_BORROWED: &str = "E0312";
const E_BORROW_ESCAPE: &str = "E0313";

#[derive(Debug, Clone)]
struct BindingState {
    moved_at: Option<Span>,
    is_copy: bool,
    is_param: bool,
    active_borrows: Vec<ActiveBorrow>,
    borrow_origins: Vec<BorrowOrigin>,
    borrowed_closure: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveBorrow {
    holder: String,
    mutable: bool,
    span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BorrowOrigin {
    name: String,
    mutable: bool,
    span: Span,
}

pub fn check_module(module: &Module, sink: &mut DiagnosticSink) {
    let mut copy_structs = HashSet::new();
    loop {
        let previous_count = copy_structs.len();
        for structure in &module.structs {
            if structure
                .fields
                .iter()
                .all(|(_, ty)| is_copy_eligible(ty, &copy_structs))
            {
                copy_structs.insert(structure.name.clone());
            }
        }
        if copy_structs.len() == previous_count {
            break;
        }
    }
    for func in &module.functions {
        if matches!(func.mode, Mode::Native) {
            check_function(func, &copy_structs, sink);
        }
    }
}

fn is_copy_eligible(ty: &Ty, copy_structs: &HashSet<String>) -> bool {
    // Runtime strings are immutable headers; push/pop create fresh headers.
    match ty {
        Ty::Int
        | Ty::Int8
        | Ty::Int16
        | Ty::Int32
        | Ty::UInt
        | Ty::UInt8
        | Ty::UInt16
        | Ty::UInt32
        | Ty::Float
        | Ty::Float32
        | Ty::Bool
        | Ty::Char
        | Ty::Unit
        | Ty::String
        | Ty::Pointer(_, _)
        | Ty::Reference(_, false) => true,
        Ty::Option(inner) => is_copy_eligible(inner, copy_structs),
        Ty::Result(ok, err) => {
            is_copy_eligible(ok, copy_structs) && is_copy_eligible(err, copy_structs)
        }
        Ty::List(_) => false,
        Ty::FixedArray(inner, _) => is_copy_eligible(inner, copy_structs),
        Ty::Tuple(types) => types.iter().all(|ty| is_copy_eligible(ty, copy_structs)),
        Ty::Named(name, _) => name == "Ptr" || copy_structs.contains(name),
        Ty::Reference(_, true)
        | Ty::TaskHandle(_)
        | Ty::Unknown
        | Ty::Error
        | Ty::Fn(_, _) => false,
    }
}

fn check_function(func: &Function, copy_structs: &HashSet<String>, sink: &mut DiagnosticSink) {
    let mut bindings = HashMap::new();
    for (name, ty) in &func.params {
        let borrow_origins = match ty {
            Ty::Reference(_, mutable) => vec![BorrowOrigin {
                name: name.clone(),
                mutable: *mutable,
                span: Span { start: 0, end: 0 },
            }],
            _ => Vec::new(),
        };
        bindings.insert(
            name.clone(),
            BindingState {
                moved_at: None,
                is_copy: is_copy_eligible(ty, copy_structs),
                is_param: true,
                active_borrows: Vec::new(),
                borrow_origins,
                borrowed_closure: false,
            },
        );
    }
    let mut last_uses = HashMap::new();
    collect_last_uses_stmts(&func.body, &mut last_uses, false);
    check_stmts(&func.body, &mut bindings, copy_structs, sink, &last_uses);
    if let Some(TypedStmt {
        kind: TypedStmtKind::Expr(expr),
        ..
    }) = func.body.last()
    {
        check_return_escape(expr, &bindings, sink);
    }
}

fn check_stmts(
    stmts: &[TypedStmt],
    bindings: &mut HashMap<String, BindingState>,
    copy_structs: &HashSet<String>,
    sink: &mut DiagnosticSink,
    last_uses: &HashMap<String, usize>,
) {
    for stmt in stmts {
        check_stmt(stmt, bindings, copy_structs, sink, last_uses);
    }
}

fn check_stmt(
    stmt: &TypedStmt,
    bindings: &mut HashMap<String, BindingState>,
    copy_structs: &HashSet<String>,
    sink: &mut DiagnosticSink,
    last_uses: &HashMap<String, usize>,
) {
    match &stmt.kind {
        TypedStmtKind::Let { name, ty, value }
        | TypedStmtKind::Var { name, ty, value }
        | TypedStmtKind::Decl { name, ty, value } => {
            check_expr(value, bindings, copy_structs, sink, last_uses);
            let borrow_origins = collect_borrow_origins(value, bindings);
            let borrowed_closure = is_borrowed_closure(value, bindings);
            consume_expr(value, bindings, sink);
            bindings.insert(
                name.clone(),
                BindingState {
                    moved_at: None,
                    is_copy: is_copy_eligible(ty, copy_structs),
                    is_param: false,
                    active_borrows: Vec::new(),
                    borrow_origins: borrow_origins.clone(),
                    borrowed_closure,
                },
            );
            register_borrows(name, &borrow_origins, bindings);
        }
        TypedStmtKind::Expr(expr) => {
            check_expr(expr, bindings, copy_structs, sink, last_uses);
            consume_expr(expr, bindings, sink);
        }
        TypedStmtKind::Return(Some(expr)) | TypedStmtKind::Break(Some(expr)) => {
            check_expr(expr, bindings, copy_structs, sink, last_uses);
            if matches!(&stmt.kind, TypedStmtKind::Return(Some(_))) {
                check_return_escape(expr, bindings, sink);
            }
            consume_expr(expr, bindings, sink);
        }
        TypedStmtKind::Return(None) | TypedStmtKind::Break(None) | TypedStmtKind::Continue => {}
        TypedStmtKind::Assign { target, op, value } => {
            if let Some(name) = place_root_name(target) {
                if let Some(state) = bindings.get(&name) {
                    if !state.active_borrows.is_empty() {
                        emit_borrow_conflict(
                            &name,
                            &target.span,
                            &state.active_borrows[0],
                            "mutate",
                            sink,
                        );
                    }
                }
            }
            if let TypedExprKind::Ident(name) = &target.kind {
                if *op != crate::ast::AssignOp::Eq {
                    check_expr(target, bindings, copy_structs, sink, last_uses);
                }
                check_expr(value, bindings, copy_structs, sink, last_uses);
                let assigned_origins = if *op == crate::ast::AssignOp::Eq {
                    collect_borrow_origins(value, bindings)
                } else {
                    Vec::new()
                };
                let assigned_borrowed_closure =
                    *op == crate::ast::AssignOp::Eq && is_borrowed_closure(value, bindings);
                if *op != crate::ast::AssignOp::Eq {
                    consume_expr(target, bindings, sink);
                }
                consume_expr(value, bindings, sink);
                if *op == crate::ast::AssignOp::Eq {
                    release_holder(name, bindings);
                }
                if let Some(state) = bindings.get_mut(name) {
                    state.moved_at = None;
                    if *op == crate::ast::AssignOp::Eq {
                        state.borrow_origins = assigned_origins.clone();
                        state.borrowed_closure = assigned_borrowed_closure;
                    }
                }
                if *op == crate::ast::AssignOp::Eq {
                    register_borrows(name, &assigned_origins, bindings);
                }
            } else {
                check_expr(target, bindings, copy_structs, sink, last_uses);
                check_expr(value, bindings, copy_structs, sink, last_uses);
                consume_expr(value, bindings, sink);
            }
        }
        TypedStmtKind::If {
            condition,
            then_body,
            else_body,
        } => {
            check_expr(condition, bindings, copy_structs, sink, last_uses);
            let before = bindings.clone();
            let mut then_state = before.clone();
            check_stmts(then_body, &mut then_state, copy_structs, sink, last_uses);
            let mut branches = vec![then_state];
            if let Some(else_body) = else_body {
                let mut else_state = before.clone();
                check_stmts(else_body, &mut else_state, copy_structs, sink, last_uses);
                branches.push(else_state);
            } else {
                branches.push(before.clone());
            }
            merge_branch_states(bindings, &before, &branches);
        }
        TypedStmtKind::While { condition, body } => {
            check_expr(condition, bindings, copy_structs, sink, last_uses);
            let before_body = bindings.clone();
            let mut body_state = before_body.clone();
            check_stmts(body, &mut body_state, copy_structs, sink, last_uses);
            merge_branch_states(bindings, &before_body, &[before_body.clone(), body_state]);
        }
        TypedStmtKind::Loop { body } => {
            let before = bindings.clone();
            let mut body_state = before.clone();
            check_stmts(body, &mut body_state, copy_structs, sink, last_uses);
            merge_branch_states(bindings, &before, &[before.clone(), body_state]);
        }
        TypedStmtKind::For {
            binding,
            iterable,
            body,
        } => {
            check_expr(iterable, bindings, copy_structs, sink, last_uses);
            let before = bindings.clone();
            let mut body_state = before.clone();
            let item_ty = match &iterable.kind {
                TypedExprKind::Range { .. } => Ty::Int,
                _ => match &iterable.ty {
                    Ty::List(inner) => inner.as_ref().clone(),
                    Ty::Tuple(items) => items.first().cloned().unwrap_or(Ty::Unknown),
                    _ => Ty::Unknown,
                },
            };
            body_state.insert(
                binding.clone(),
                BindingState {
                    moved_at: None,
                    is_copy: is_copy_eligible(&item_ty, copy_structs),
                    is_param: false,
                    active_borrows: Vec::new(),
                    borrow_origins: Vec::new(),
                    borrowed_closure: false,
                },
            );
            check_stmts(body, &mut body_state, copy_structs, sink, last_uses);
            merge_branch_states(bindings, &before, &[before.clone(), body_state]);
        }
        TypedStmtKind::Match { scrutinee, arms } => {
            check_expr(scrutinee, bindings, copy_structs, sink, last_uses);
            let before = bindings.clone();
            let mut branches = Vec::with_capacity(arms.len());
            for arm in arms {
                let mut arm_state = before.clone();
                if let Some(guard) = &arm.guard {
                    check_expr(guard, &mut arm_state, copy_structs, sink, last_uses);
                }
                check_stmts(&arm.body, &mut arm_state, copy_structs, sink, last_uses);
                branches.push(arm_state);
            }
            if !arms.iter().any(|arm| {
                matches!(
                    &arm.pattern,
                    crate::hir::items::TypedPattern::Wildcard
                        | crate::hir::items::TypedPattern::Ident(_)
                )
            }) {
                branches.push(before.clone());
            }
            if branches.is_empty() {
                branches.push(before.clone());
            }
            merge_branch_states(bindings, &before, &branches);
        }
        TypedStmtKind::Unsafe(body) | TypedStmtKind::TaskGroup(body) => {
            check_stmts(body, bindings, copy_structs, sink, last_uses)
        }
        TypedStmtKind::Defer(_) => {}
    }
    release_expired_borrows(bindings, stmt.span.end, last_uses);
}

fn merge_branch_states(
    output: &mut HashMap<String, BindingState>,
    base: &HashMap<String, BindingState>,
    branches: &[HashMap<String, BindingState>],
) {
    *output = base.clone();
    for (name, state) in output.iter_mut() {
        if !state.is_copy {
            state.moved_at = branches.iter().find_map(|branch| {
                branch
                    .get(name)
                    .and_then(|branch_state| branch_state.moved_at.clone())
            });
        }
        state.borrowed_closure = branches.iter().any(|branch| {
            branch
                .get(name)
                .map(|branch_state| branch_state.borrowed_closure)
                .unwrap_or(false)
        });
        state.active_borrows.clear();
        for borrow in branches
            .iter()
            .filter_map(|branch| branch.get(name))
            .flat_map(|branch_state| branch_state.active_borrows.iter())
        {
            if base.contains_key(&borrow.holder) && !state.active_borrows.contains(borrow) {
                state.active_borrows.push(borrow.clone());
            }
        }
    }
}

fn emit_borrow_conflict(
    name: &str,
    use_span: &Span,
    borrow: &ActiveBorrow,
    action: &str,
    sink: &mut DiagnosticSink,
) {
    sink.emit(
        Diagnostic::error(format!("cannot {action} `{name}` while it is borrowed"))
            .with_span(use_span.clone(), "conflicting access")
            .with_secondary_span(borrow.span.clone(), "borrow begins here")
            .with_code(E_BORROW_CONFLICT),
    );
}

fn check_borrow_conflict(
    origin: &BorrowOrigin,
    bindings: &HashMap<String, BindingState>,
    sink: &mut DiagnosticSink,
) {
    let Some(state) = bindings.get(&origin.name) else {
        return;
    };
    if let Some(previous) = state
        .active_borrows
        .iter()
        .find(|borrow| origin.mutable || borrow.mutable)
    {
        emit_borrow_conflict(
            &origin.name,
            &origin.span,
            previous,
            if origin.mutable {
                "mutably borrow"
            } else {
                "borrow"
            },
            sink,
        );
    }
}

fn check_call_borrows(
    args: &[TypedExpr],
    bindings: &HashMap<String, BindingState>,
    sink: &mut DiagnosticSink,
) {
    let mut temporary = Vec::<BorrowOrigin>::new();
    for arg in args {
        for origin in collect_borrow_origins(arg, bindings) {
            if expr_creates_borrow(arg) {
                check_borrow_conflict(&origin, bindings, sink);
            }
            if let Some(previous) = temporary.iter().find(|previous| {
                previous.name == origin.name && (previous.mutable || origin.mutable)
            }) {
                let borrow = ActiveBorrow {
                    holder: String::new(),
                    mutable: previous.mutable,
                    span: previous.span.clone(),
                };
                emit_borrow_conflict(
                    &origin.name,
                    &origin.span,
                    &borrow,
                    "pass aliased borrows",
                    sink,
                );
            }
            temporary.push(origin);
        }
    }
}

fn expr_creates_borrow(expr: &TypedExpr) -> bool {
    match &expr.kind {
        TypedExprKind::UnaryOp { op, .. } => matches!(
            op,
            crate::ast::UnaryOp::AddressOf | crate::ast::UnaryOp::AddressOfMut
        ),
        TypedExprKind::Closure { captures, .. } => captures.iter().any(|capture| {
            capture.mode != crate::ast::CaptureMode::Value
                || matches!(capture.ty, Ty::Reference(_, _))
        }),
        TypedExprKind::Tuple(items) | TypedExprKind::List(items) => {
            items.iter().any(expr_creates_borrow)
        }
        TypedExprKind::StructLit { fields, .. } => {
            fields.iter().any(|(_, value)| expr_creates_borrow(value))
        }
        TypedExprKind::EnumConstruct { payloads, .. } => {
            payloads.iter().any(expr_creates_borrow)
        }
        TypedExprKind::Some(inner)
        | TypedExprKind::Ok(inner)
        | TypedExprKind::Err(inner)
        | TypedExprKind::Spread(inner) => expr_creates_borrow(inner),
        _ => false,
    }
}

fn collect_borrow_origins(
    expr: &TypedExpr,
    bindings: &HashMap<String, BindingState>,
) -> Vec<BorrowOrigin> {
    fn append_unique(target: &mut Vec<BorrowOrigin>, origin: BorrowOrigin) {
        if !target.iter().any(|existing| {
            existing.name == origin.name
                && existing.mutable == origin.mutable
                && existing.span == origin.span
        }) {
            target.push(origin);
        }
    }

    let mut origins = Vec::new();
    if !ty_carries_borrow(&expr.ty) && !matches!(&expr.kind, TypedExprKind::Closure { .. }) {
        return origins;
    }
    match &expr.kind {
        TypedExprKind::UnaryOp { op, operand }
            if matches!(
                op,
                crate::ast::UnaryOp::AddressOf | crate::ast::UnaryOp::AddressOfMut
            ) =>
        {
            if let Some(name) = place_root_name(operand) {
                append_unique(
                    &mut origins,
                    BorrowOrigin {
                        name,
                        mutable: *op == crate::ast::UnaryOp::AddressOfMut,
                        span: expr.span.clone(),
                    },
                );
            }
        }
        TypedExprKind::Ident(name) => {
            if let Some(state) = bindings.get(name) {
                if matches!(expr.ty, Ty::Reference(_, _)) || state.borrowed_closure {
                    for origin in &state.borrow_origins {
                        append_unique(&mut origins, origin.clone());
                    }
                }
            }
        }
        TypedExprKind::Closure { captures, .. } => {
            for capture in captures {
                if capture.mode == crate::ast::CaptureMode::Value
                    && !matches!(capture.ty, Ty::Reference(_, _))
                {
                    continue;
                }
                let source_is_reference =
                    matches!(&capture.source_ty, Ty::Reference(_, _));
                if source_is_reference && capture.mode != crate::ast::CaptureMode::Mutable {
                    if let Some(source) = bindings.get(&capture.name) {
                        for source_origin in &source.borrow_origins {
                            append_unique(
                                &mut origins,
                                BorrowOrigin {
                                    mutable: capture.mode == crate::ast::CaptureMode::Value
                                        && source_origin.mutable,
                                    span: capture.span.clone(),
                                    ..source_origin.clone()
                                },
                            );
                        }
                    }
                } else {
                    append_unique(
                        &mut origins,
                        BorrowOrigin {
                            name: capture.name.clone(),
                            mutable: capture.mode == crate::ast::CaptureMode::Mutable,
                            span: capture.span.clone(),
                        },
                    );
                }
            }
        }
        TypedExprKind::Call { args, .. }
        | TypedExprKind::Tuple(args)
        | TypedExprKind::List(args) => {
            for value in args {
                for origin in collect_borrow_origins(value, bindings) {
                    append_unique(&mut origins, origin);
                }
            }
        }
        TypedExprKind::BinOp { left, right, .. } | TypedExprKind::Coalesce { left, right } => {
            for value in [left.as_ref(), right.as_ref()] {
                for origin in collect_borrow_origins(value, bindings) {
                    append_unique(&mut origins, origin);
                }
            }
        }
        TypedExprKind::UnaryOp { operand, .. }
        | TypedExprKind::Try(operand)
        | TypedExprKind::Cast(operand)
        | TypedExprKind::Some(operand)
        | TypedExprKind::Ok(operand)
        | TypedExprKind::Err(operand)
        | TypedExprKind::Spread(operand)
        | TypedExprKind::Member {
            object: operand, ..
        } => {
            for origin in collect_borrow_origins(operand, bindings) {
                append_unique(&mut origins, origin);
            }
        }
        TypedExprKind::EnumConstruct { payloads, .. } => {
            for payload in payloads {
                for origin in collect_borrow_origins(payload, bindings) {
                    append_unique(&mut origins, origin);
                }
            }
        }
        TypedExprKind::Index { object, index } => {
            for value in [object.as_ref(), index.as_ref()] {
                for origin in collect_borrow_origins(value, bindings) {
                    append_unique(&mut origins, origin);
                }
            }
        }
        TypedExprKind::Range { start, end, .. } => {
            for value in [start.as_ref(), end.as_ref()] {
                for origin in collect_borrow_origins(value, bindings) {
                    append_unique(&mut origins, origin);
                }
            }
        }
        TypedExprKind::IfExpr {
            condition,
            then_expr,
            else_expr,
        } => {
            for value in std::iter::once(condition.as_ref())
                .chain(std::iter::once(then_expr.as_ref()))
                .chain(else_expr.iter().map(Box::as_ref))
            {
                for origin in collect_borrow_origins(value, bindings) {
                    append_unique(&mut origins, origin);
                }
            }
        }
        TypedExprKind::MatchExpr { scrutinee, arms } => {
            for origin in collect_borrow_origins(scrutinee, bindings) {
                append_unique(&mut origins, origin);
            }
            for arm in arms {
                if let Some(guard) = &arm.guard {
                    for origin in collect_borrow_origins(guard, bindings) {
                        append_unique(&mut origins, origin);
                    }
                }
            }
        }
        TypedExprKind::StructLit { fields, .. } => {
            for (_, value) in fields {
                for origin in collect_borrow_origins(value, bindings) {
                    append_unique(&mut origins, origin);
                }
            }
        }
        TypedExprKind::StringInterp(parts) => {
            for part in parts {
                if let crate::hir::items::TypedInterpPart::Expr(value) = part {
                    for origin in collect_borrow_origins(value, bindings) {
                        append_unique(&mut origins, origin);
                    }
                }
            }
        }
        _ => {}
    }
    origins
}

fn ty_carries_borrow(ty: &Ty) -> bool {
    match ty {
        Ty::Reference(_, _) | Ty::Fn(_, _) => true,
        Ty::Option(inner) | Ty::List(inner) | Ty::FixedArray(inner, _) => ty_carries_borrow(inner),
        Ty::Result(ok, err) => ty_carries_borrow(ok) || ty_carries_borrow(err),
        Ty::Tuple(items) | Ty::Named(_, items) => items.iter().any(ty_carries_borrow),
        _ => false,
    }
}

fn place_root_name(expr: &TypedExpr) -> Option<String> {
    match &expr.kind {
        TypedExprKind::Ident(name) => Some(name.clone()),
        TypedExprKind::Member { object, .. }
        | TypedExprKind::Index { object, .. }
        | TypedExprKind::UnaryOp {
            op: crate::ast::UnaryOp::Deref,
            operand: object,
        } => place_root_name(object),
        _ => None,
    }
}

fn is_borrowed_closure(expr: &TypedExpr, bindings: &HashMap<String, BindingState>) -> bool {
    match &expr.kind {
        TypedExprKind::Closure { captures, .. } => captures.iter().any(|capture| {
            capture.mode != crate::ast::CaptureMode::Value
                || matches!(capture.ty, Ty::Reference(_, _))
        }),
        TypedExprKind::Ident(name) => bindings
            .get(name)
            .map(|state| state.borrowed_closure)
            .unwrap_or(false),
        _ => false,
    }
}

fn register_borrows(
    holder: &str,
    origins: &[BorrowOrigin],
    bindings: &mut HashMap<String, BindingState>,
) {
    for origin in origins {
        if let Some(root) = bindings.get_mut(&origin.name) {
            let borrow = ActiveBorrow {
                holder: holder.to_string(),
                mutable: origin.mutable,
                span: origin.span.clone(),
            };
            if !root.active_borrows.contains(&borrow) {
                root.active_borrows.push(borrow);
            }
        }
    }
}

fn release_holder(holder: &str, bindings: &mut HashMap<String, BindingState>) {
    for state in bindings.values_mut() {
        state
            .active_borrows
            .retain(|borrow| borrow.holder != holder);
    }
}

fn check_return_escape(
    expr: &TypedExpr,
    bindings: &HashMap<String, BindingState>,
    sink: &mut DiagnosticSink,
) {
    if is_borrowed_closure(expr, bindings) {
        let origin = collect_borrow_origins(expr, bindings).into_iter().next();
        let mut diagnostic =
            Diagnostic::error("a closure that captures a borrow cannot escape its referent")
                .with_span(expr.span.clone(), "borrowed closure returned here")
                .with_code(E_BORROW_ESCAPE);
        if let Some(origin) = origin {
            diagnostic = diagnostic.with_secondary_span(origin.span, "borrow captured here");
        }
        sink.emit(diagnostic);
        return;
    }
    if !matches!(expr.ty, Ty::Reference(_, _)) {
        return;
    }
    for origin in collect_borrow_origins(expr, bindings) {
        if bindings
            .get(&origin.name)
            .map(|state| !state.is_param)
            .unwrap_or(false)
        {
            sink.emit(
                Diagnostic::error(format!(
                    "reference to local value `{}` cannot escape its scope",
                    origin.name
                ))
                .with_span(expr.span.clone(), "reference returned here")
                .with_secondary_span(origin.span, "borrow originates here")
                .with_code(E_BORROW_ESCAPE),
            );
            break;
        }
    }
}

fn release_expired_borrows(
    bindings: &mut HashMap<String, BindingState>,
    statement_end: usize,
    last_uses: &HashMap<String, usize>,
) {
    for state in bindings.values_mut() {
        state.active_borrows.retain(|borrow| {
            last_uses
                .get(&borrow.holder)
                .map(|last_use| *last_use > statement_end)
                .unwrap_or(false)
        });
    }
}

fn collect_last_uses_stmts(
    stmts: &[TypedStmt],
    last_uses: &mut HashMap<String, usize>,
    deferred: bool,
) {
    for stmt in stmts {
        match &stmt.kind {
            TypedStmtKind::Let { value, .. }
            | TypedStmtKind::Var { value, .. }
            | TypedStmtKind::Decl { value, .. }
            | TypedStmtKind::Expr(value)
            | TypedStmtKind::Return(Some(value))
            | TypedStmtKind::Break(Some(value)) => {
                collect_last_uses_expr(value, last_uses, deferred);
            }
            TypedStmtKind::Assign { target, value, .. } => {
                collect_last_uses_expr(target, last_uses, deferred);
                collect_last_uses_expr(value, last_uses, deferred);
            }
            TypedStmtKind::If {
                condition,
                then_body,
                else_body,
            } => {
                collect_last_uses_expr(condition, last_uses, deferred);
                collect_last_uses_stmts(then_body, last_uses, deferred);
                if let Some(body) = else_body {
                    collect_last_uses_stmts(body, last_uses, deferred);
                }
            }
            TypedStmtKind::While { condition, body } => {
                collect_last_uses_expr(condition, last_uses, deferred);
                collect_last_uses_stmts(body, last_uses, deferred);
            }
            TypedStmtKind::Loop { body }
            | TypedStmtKind::Unsafe(body)
            | TypedStmtKind::TaskGroup(body) => {
                collect_last_uses_stmts(body, last_uses, deferred);
            }
            TypedStmtKind::For { iterable, body, .. } => {
                collect_last_uses_expr(iterable, last_uses, deferred);
                collect_last_uses_stmts(body, last_uses, deferred);
            }
            TypedStmtKind::Match { scrutinee, arms } => {
                collect_last_uses_expr(scrutinee, last_uses, deferred);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        collect_last_uses_expr(guard, last_uses, deferred);
                    }
                    collect_last_uses_stmts(&arm.body, last_uses, deferred);
                }
            }
            TypedStmtKind::Defer(expr) => collect_last_uses_expr(expr, last_uses, true),
            TypedStmtKind::Return(None) | TypedStmtKind::Break(None) | TypedStmtKind::Continue => {}
        }
    }
}

fn collect_last_uses_expr(
    expr: &TypedExpr,
    last_uses: &mut HashMap<String, usize>,
    deferred: bool,
) {
    fn visit(expr: &TypedExpr, last_uses: &mut HashMap<String, usize>, deferred: bool) {
        match &expr.kind {
            TypedExprKind::Ident(name) => {
                let offset = if deferred {
                    usize::MAX
                } else {
                    expr.span.start
                };
                last_uses
                    .entry(name.clone())
                    .and_modify(|last| *last = (*last).max(offset))
                    .or_insert(offset);
            }
            TypedExprKind::Call { callee, args } => {
                visit(callee, last_uses, deferred);
                for arg in args {
                    visit(arg, last_uses, deferred);
                }
            }
            TypedExprKind::BinOp { left, right, .. } | TypedExprKind::Coalesce { left, right } => {
                visit(left, last_uses, deferred);
                visit(right, last_uses, deferred);
            }
            TypedExprKind::UnaryOp { operand, .. }
            | TypedExprKind::Try(operand)
            | TypedExprKind::Cast(operand)
            | TypedExprKind::Some(operand)
            | TypedExprKind::Ok(operand)
            | TypedExprKind::Err(operand)
            | TypedExprKind::Spread(operand)
            | TypedExprKind::Member {
                object: operand, ..
            } => visit(operand, last_uses, deferred),
            TypedExprKind::Tuple(items) | TypedExprKind::List(items) => {
                for item in items {
                    visit(item, last_uses, deferred);
                }
            }
            TypedExprKind::EnumConstruct { payloads, .. } => {
                for payload in payloads {
                    visit(payload, last_uses, deferred);
                }
            }
            TypedExprKind::Index { object, index } => {
                visit(object, last_uses, deferred);
                visit(index, last_uses, deferred);
            }
            TypedExprKind::Range { start, end, .. } => {
                visit(start, last_uses, deferred);
                visit(end, last_uses, deferred);
            }
            TypedExprKind::IfExpr {
                condition,
                then_expr,
                else_expr,
            } => {
                visit(condition, last_uses, deferred);
                visit(then_expr, last_uses, deferred);
                if let Some(else_expr) = else_expr {
                    visit(else_expr, last_uses, deferred);
                }
            }
            TypedExprKind::MatchExpr { scrutinee, arms } => {
                visit(scrutinee, last_uses, deferred);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        visit(guard, last_uses, deferred);
                    }
                }
            }
            TypedExprKind::StructLit { fields, .. } => {
                for (_, value) in fields {
                    visit(value, last_uses, deferred);
                }
            }
            TypedExprKind::StringInterp(parts) => {
                for part in parts {
                    if let crate::hir::items::TypedInterpPart::Expr(value) = part {
                        visit(value, last_uses, deferred);
                    }
                }
            }
            TypedExprKind::Closure { captures, .. } => {
                for capture in captures {
                    let offset = if deferred {
                        usize::MAX
                    } else {
                        capture.span.start
                    };
                    last_uses
                        .entry(capture.name.clone())
                        .and_modify(|last| *last = (*last).max(offset))
                        .or_insert(offset);
                }
            }
            TypedExprKind::IntLit(_)
            | TypedExprKind::FloatLit(_)
            | TypedExprKind::BoolLit(_)
            | TypedExprKind::CharLit(_)
            | TypedExprKind::StringLit(_)
            | TypedExprKind::UiToken { .. }
            | TypedExprKind::None
            | TypedExprKind::Null
            | TypedExprKind::EnumVariant { .. }
            | TypedExprKind::LayoutOf { .. } => {}
        }
    }

    visit(expr, last_uses, deferred);
}

fn check_expr(
    expr: &TypedExpr,
    bindings: &mut HashMap<String, BindingState>,
    copy_structs: &HashSet<String>,
    sink: &mut DiagnosticSink,
    last_uses: &HashMap<String, usize>,
) {
    match &expr.kind {
        TypedExprKind::Ident(name) => {
            if let Some(state) = bindings.get(name) {
                if !state.is_copy {
                    if let Some(moved_at) = &state.moved_at {
                        let use_span = expr.span.clone();
                        sink.emit(
                            Diagnostic::error(format!("use of moved value `{name}`"))
                                .with_span(use_span.clone(), "value used here after being moved")
                                .with_secondary_span(moved_at.clone(), "value moved here")
                                .with_code(E_USE_AFTER_MOVE)
                                .with_suggestion(Suggestion {
                                    message: format!(
                                        "clone `{name}` before the move if you need it again, or reorder so the move happens last"
                                    ),
                                    replacement: format!("{name}.clone()"),
                                    span: use_span,
                                }),
                        );
                    }
                }
                if let Some(borrow) = state.active_borrows.iter().find(|borrow| borrow.mutable) {
                    emit_borrow_conflict(name, &expr.span, borrow, "read", sink);
                }
            }
        }
        TypedExprKind::Call { callee, args } => {
            check_expr(callee, bindings, copy_structs, sink, last_uses);
            for arg in args {
                check_expr(arg, bindings, copy_structs, sink, last_uses);
            }
            check_call_borrows(args, bindings, sink);
        }
        TypedExprKind::BinOp { left, right, .. } | TypedExprKind::Coalesce { left, right } => {
            check_expr(left, bindings, copy_structs, sink, last_uses);
            check_expr(right, bindings, copy_structs, sink, last_uses);
        }
        TypedExprKind::UnaryOp { op, operand } => {
            check_expr(operand, bindings, copy_structs, sink, last_uses);
            if matches!(
                op,
                crate::ast::UnaryOp::AddressOf | crate::ast::UnaryOp::AddressOfMut
            ) {
                if let Some(name) = place_root_name(operand) {
                    let origin = BorrowOrigin {
                        name,
                        mutable: *op == crate::ast::UnaryOp::AddressOfMut,
                        span: expr.span.clone(),
                    };
                    check_borrow_conflict(&origin, bindings, sink);
                }
            }
        }
        TypedExprKind::Try(operand)
        | TypedExprKind::Cast(operand)
        | TypedExprKind::Member {
            object: operand, ..
        }
        | TypedExprKind::Spread(operand) => {
            check_expr(operand, bindings, copy_structs, sink, last_uses)
        }
        TypedExprKind::Some(inner) | TypedExprKind::Ok(inner) | TypedExprKind::Err(inner) => {
            check_expr(inner, bindings, copy_structs, sink, last_uses)
        }
        TypedExprKind::Tuple(items) | TypedExprKind::List(items) => {
            for item in items {
                check_expr(item, bindings, copy_structs, sink, last_uses);
            }
        }
        TypedExprKind::EnumConstruct { payloads, .. } => {
            for payload in payloads {
                check_expr(payload, bindings, copy_structs, sink, last_uses);
            }
        }
        TypedExprKind::Index { object, index } => {
            check_expr(object, bindings, copy_structs, sink, last_uses);
            check_expr(index, bindings, copy_structs, sink, last_uses);
        }
        TypedExprKind::Range { start, end, .. } => {
            check_expr(start, bindings, copy_structs, sink, last_uses);
            check_expr(end, bindings, copy_structs, sink, last_uses);
        }
        TypedExprKind::IfExpr {
            condition,
            then_expr,
            else_expr,
        } => {
            check_expr(condition, bindings, copy_structs, sink, last_uses);
            let before = bindings.clone();
            let mut branches = vec![before.clone()];
            let mut then_state = before.clone();
            check_expr(then_expr, &mut then_state, copy_structs, sink, last_uses);
            branches[0] = then_state;
            if let Some(else_expr) = else_expr {
                let mut else_state = before.clone();
                check_expr(else_expr, &mut else_state, copy_structs, sink, last_uses);
                branches.push(else_state);
            } else {
                branches.push(before.clone());
            }
            merge_branch_states(bindings, &before, &branches);
        }
        TypedExprKind::MatchExpr { scrutinee, arms } => {
            check_expr(scrutinee, bindings, copy_structs, sink, last_uses);
            let before = bindings.clone();
            let mut branches = Vec::with_capacity(arms.len());
            for arm in arms {
                let mut arm_state = before.clone();
                if let Some(guard) = &arm.guard {
                    check_expr(guard, &mut arm_state, copy_structs, sink, last_uses);
                }
                check_stmts(&arm.body, &mut arm_state, copy_structs, sink, last_uses);
                branches.push(arm_state);
            }
            if !arms.iter().any(|arm| {
                matches!(
                    arm.pattern,
                    crate::hir::items::TypedPattern::Wildcard
                        | crate::hir::items::TypedPattern::Ident(_)
                )
            }) {
                branches.push(before.clone());
            }
            if branches.is_empty() {
                branches.push(before.clone());
            }
            merge_branch_states(bindings, &before, &branches);
        }
        TypedExprKind::StructLit { fields, .. } => {
            for (_, value) in fields {
                check_expr(value, bindings, copy_structs, sink, last_uses);
            }
        }
        TypedExprKind::StringInterp(parts) => {
            for part in parts {
                if let crate::hir::items::TypedInterpPart::Expr(value) = part {
                    check_expr(value, bindings, copy_structs, sink, last_uses);
                }
            }
        }
        TypedExprKind::IntLit(_)
        | TypedExprKind::FloatLit(_)
        | TypedExprKind::BoolLit(_)
        | TypedExprKind::CharLit(_)
        | TypedExprKind::StringLit(_)
        | TypedExprKind::UiToken { .. }
        | TypedExprKind::None
        | TypedExprKind::Null
        | TypedExprKind::EnumVariant { .. }
        | TypedExprKind::LayoutOf { .. } => {}
        TypedExprKind::Closure {
            captures,
            legacy_implicit_captures: _,
            ..
        } => {
            let mut temporary = Vec::<BorrowOrigin>::new();
            for capture in captures {
                if capture.mode != crate::ast::CaptureMode::Value
                    || matches!(capture.ty, Ty::Reference(_, _))
                {
                    let origin = BorrowOrigin {
                        name: capture.name.clone(),
                        mutable: capture.mode == crate::ast::CaptureMode::Mutable,
                        span: capture.span.clone(),
                    };
                    check_borrow_conflict(&origin, bindings, sink);
                    if let Some(previous) = temporary.iter().find(|previous| {
                        previous.name == origin.name && (previous.mutable || origin.mutable)
                    }) {
                        let borrow = ActiveBorrow {
                            holder: String::new(),
                            mutable: previous.mutable,
                            span: previous.span.clone(),
                        };
                        emit_borrow_conflict(
                            &origin.name,
                            &origin.span,
                            &borrow,
                            "capture aliased borrows",
                            sink,
                        );
                    }
                    temporary.push(origin);
                }
            }
        }
    }
}

fn consume_expr(
    expr: &TypedExpr,
    bindings: &mut HashMap<String, BindingState>,
    sink: &mut DiagnosticSink,
) {
    match &expr.kind {
        TypedExprKind::Ident(name) => {
            if let Some(state) = bindings.get_mut(name) {
                if !state.active_borrows.is_empty() && !state.is_copy {
                    let borrow = state.active_borrows[0].clone();
                    sink.emit(
                        Diagnostic::error(format!("cannot move `{name}` while it is borrowed"))
                            .with_span(expr.span.clone(), "value moved here")
                            .with_secondary_span(borrow.span, "borrow begins here")
                            .with_code(E_MOVE_WHILE_BORROWED),
                    );
                    return;
                }
                if !state.is_copy && state.moved_at.is_none() {
                    state.moved_at = Some(expr.span.clone());
                }
            }
        }
        TypedExprKind::Tuple(items) | TypedExprKind::List(items) => {
            for item in items {
                consume_expr(item, bindings, sink);
            }
        }
        TypedExprKind::EnumConstruct { payloads, .. } => {
            for payload in payloads {
                consume_expr(payload, bindings, sink);
            }
        }
        TypedExprKind::StructLit { fields, .. } => {
            for (_, value) in fields {
                consume_expr(value, bindings, sink);
            }
        }
        TypedExprKind::UnaryOp { op, operand } => {
            if !matches!(
                op,
                crate::ast::UnaryOp::AddressOf
                    | crate::ast::UnaryOp::AddressOfMut
                    | crate::ast::UnaryOp::RawAddressOf
                    | crate::ast::UnaryOp::RawAddressOfMut
            ) {
                consume_expr(operand, bindings, sink);
            }
        }
        TypedExprKind::Try(inner)
        | TypedExprKind::Some(inner)
        | TypedExprKind::Ok(inner)
        | TypedExprKind::Err(inner)
        | TypedExprKind::Spread(inner) => consume_expr(inner, bindings, sink),
        TypedExprKind::Coalesce { left, right } => {
            let before = bindings.clone();
            let mut left_state = before.clone();
            consume_expr(left, &mut left_state, sink);
            let mut right_state = left_state.clone();
            consume_expr(right, &mut right_state, sink);
            merge_branch_states(bindings, &before, &[left_state, right_state]);
        }
        TypedExprKind::IfExpr {
            condition: _,
            then_expr,
            else_expr,
        } => {
            let before = bindings.clone();
            let mut branches = vec![before.clone()];
            let mut then_state = before.clone();
            consume_expr(then_expr, &mut then_state, sink);
            branches[0] = then_state;
            if let Some(else_expr) = else_expr {
                let mut else_state = before.clone();
                consume_expr(else_expr, &mut else_state, sink);
                branches.push(else_state);
            } else {
                branches.push(before.clone());
            }
            merge_branch_states(bindings, &before, &branches);
        }
        TypedExprKind::Closure {
            captures,
            legacy_implicit_captures: false,
            ..
        } => {
            for capture in captures {
                if capture.mode == crate::ast::CaptureMode::Value {
                    let capture_expr = TypedExpr {
                        kind: TypedExprKind::Ident(capture.name.clone()),
                        ty: capture.ty.clone(),
                        span: capture.span.clone(),
                    };
                    consume_expr(&capture_expr, bindings, sink);
                }
            }
        }
        _ => {}
    }
}
