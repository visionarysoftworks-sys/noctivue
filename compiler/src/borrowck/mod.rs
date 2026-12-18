//! Native-mode ownership checking for move-only values.
//!
//! The language currently has no reference/borrow syntax. This pass therefore
//! enforces the ownership rule that is expressible today: a move-only local
//! cannot be read after it has been consumed, unless it is reinitialized.
//! Function arguments are implicitly borrowed for the call because parameters
//! cannot mutate caller-owned values. Branches merge conservatively, so a
//! value moved on any reachable path is considered unavailable afterward.

use std::collections::{HashMap, HashSet};

use crate::diagnostics::{Diagnostic, DiagnosticSink, Span, Suggestion};
use crate::hir::items::{Function, Module, TypedExpr, TypedExprKind, TypedStmt, TypedStmtKind};
use crate::hir::types::{Mode, Ty};

const E_USE_AFTER_MOVE: &str = "E0310";

#[derive(Debug, Clone)]
struct BindingState {
    moved_at: Option<Span>,
    is_copy: bool,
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
        | Ty::Pointer(_, _) => true,
        Ty::Option(inner) => is_copy_eligible(inner, copy_structs),
        Ty::Result(ok, err) => {
            is_copy_eligible(ok, copy_structs) && is_copy_eligible(err, copy_structs)
        }
        Ty::List(_) => false,
        Ty::FixedArray(inner, _) => is_copy_eligible(inner, copy_structs),
        Ty::Tuple(types) => types.iter().all(|ty| is_copy_eligible(ty, copy_structs)),
        Ty::Named(name, _) => name == "Ptr" || copy_structs.contains(name),
        Ty::Unknown | Ty::Error | Ty::Fn(_, _) => false,
    }
}

fn check_function(func: &Function, copy_structs: &HashSet<String>, sink: &mut DiagnosticSink) {
    let mut bindings = HashMap::new();
    for (name, ty) in &func.params {
        bindings.insert(
            name.clone(),
            BindingState {
                moved_at: None,
                is_copy: is_copy_eligible(ty, copy_structs),
            },
        );
    }
    check_stmts(&func.body, &mut bindings, copy_structs, sink);
}

fn check_stmts(
    stmts: &[TypedStmt],
    bindings: &mut HashMap<String, BindingState>,
    copy_structs: &HashSet<String>,
    sink: &mut DiagnosticSink,
) {
    for stmt in stmts {
        check_stmt(stmt, bindings, copy_structs, sink);
    }
}

fn check_stmt(
    stmt: &TypedStmt,
    bindings: &mut HashMap<String, BindingState>,
    copy_structs: &HashSet<String>,
    sink: &mut DiagnosticSink,
) {
    match &stmt.kind {
        TypedStmtKind::Let { name, ty, value }
        | TypedStmtKind::Var { name, ty, value }
        | TypedStmtKind::Decl { name, ty, value } => {
            check_expr(value, bindings, copy_structs, sink);
            consume_expr(value, bindings);
            bindings.insert(
                name.clone(),
                BindingState {
                    moved_at: None,
                    is_copy: is_copy_eligible(ty, copy_structs),
                },
            );
        }
        TypedStmtKind::Expr(expr) => {
            check_expr(expr, bindings, copy_structs, sink);
            consume_expr(expr, bindings);
        }
        TypedStmtKind::Return(Some(expr)) | TypedStmtKind::Break(Some(expr)) => {
            check_expr(expr, bindings, copy_structs, sink);
            consume_expr(expr, bindings);
        }
        TypedStmtKind::Return(None) | TypedStmtKind::Break(None) | TypedStmtKind::Continue => {}
        TypedStmtKind::Assign { target, op, value } => {
            if let TypedExprKind::Ident(name) = &target.kind {
                if *op != crate::ast::AssignOp::Eq {
                    check_expr(target, bindings, copy_structs, sink);
                }
                check_expr(value, bindings, copy_structs, sink);
                if *op != crate::ast::AssignOp::Eq {
                    consume_expr(target, bindings);
                }
                consume_expr(value, bindings);
                if let Some(state) = bindings.get_mut(name) {
                    state.moved_at = None;
                }
            } else {
                check_expr(target, bindings, copy_structs, sink);
                check_expr(value, bindings, copy_structs, sink);
                consume_expr(value, bindings);
            }
        }
        TypedStmtKind::If {
            condition,
            then_body,
            else_body,
        } => {
            check_expr(condition, bindings, copy_structs, sink);
            let before = bindings.clone();
            let mut then_state = before.clone();
            check_stmts(then_body, &mut then_state, copy_structs, sink);
            let mut branches = vec![then_state];
            if let Some(else_body) = else_body {
                let mut else_state = before.clone();
                check_stmts(else_body, &mut else_state, copy_structs, sink);
                branches.push(else_state);
            } else {
                branches.push(before.clone());
            }
            merge_branch_states(bindings, &before, &branches);
        }
        TypedStmtKind::While { condition, body } => {
            check_expr(condition, bindings, copy_structs, sink);
            let before_body = bindings.clone();
            let mut body_state = before_body.clone();
            check_stmts(body, &mut body_state, copy_structs, sink);
            merge_branch_states(bindings, &before_body, &[before_body.clone(), body_state]);
        }
        TypedStmtKind::Loop { body } => {
            let before = bindings.clone();
            let mut body_state = before.clone();
            check_stmts(body, &mut body_state, copy_structs, sink);
            merge_branch_states(bindings, &before, &[before.clone(), body_state]);
        }
        TypedStmtKind::For {
            binding,
            iterable,
            body,
        } => {
            check_expr(iterable, bindings, copy_structs, sink);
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
                },
            );
            check_stmts(body, &mut body_state, copy_structs, sink);
            merge_branch_states(bindings, &before, &[before.clone(), body_state]);
        }
        TypedStmtKind::Match { scrutinee, arms } => {
            check_expr(scrutinee, bindings, copy_structs, sink);
            let before = bindings.clone();
            let mut branches = Vec::with_capacity(arms.len());
            for arm in arms {
                let mut arm_state = before.clone();
                if let Some(guard) = &arm.guard {
                    check_expr(guard, &mut arm_state, copy_structs, sink);
                }
                check_stmts(&arm.body, &mut arm_state, copy_structs, sink);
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
        TypedStmtKind::Unsafe(body) => check_stmts(body, bindings, copy_structs, sink),
        TypedStmtKind::Defer(_) => {}
    }
}

fn merge_branch_states(
    output: &mut HashMap<String, BindingState>,
    base: &HashMap<String, BindingState>,
    branches: &[HashMap<String, BindingState>],
) {
    *output = base.clone();
    for (name, state) in output.iter_mut() {
        if state.is_copy {
            continue;
        }
        state.moved_at = branches.iter().find_map(|branch| {
            branch
                .get(name)
                .and_then(|branch_state| branch_state.moved_at.clone())
        });
    }
}

fn check_expr(
    expr: &TypedExpr,
    bindings: &mut HashMap<String, BindingState>,
    copy_structs: &HashSet<String>,
    sink: &mut DiagnosticSink,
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
            }
        }
        TypedExprKind::Call { callee, args } => {
            check_expr(callee, bindings, copy_structs, sink);
            for arg in args {
                check_expr(arg, bindings, copy_structs, sink);
            }
            // Calls borrow arguments for the call duration. The language
            // has no explicit reference syntax yet, and functions cannot
            // mutate caller-owned values through their parameters.
        }
        TypedExprKind::BinOp { left, right, .. } | TypedExprKind::Coalesce { left, right } => {
            check_expr(left, bindings, copy_structs, sink);
            check_expr(right, bindings, copy_structs, sink);
        }
        TypedExprKind::UnaryOp { operand, .. }
        | TypedExprKind::Try(operand)
        | TypedExprKind::Cast(operand)
        | TypedExprKind::Member {
            object: operand, ..
        }
        | TypedExprKind::Spread(operand) => check_expr(operand, bindings, copy_structs, sink),
        TypedExprKind::Some(inner) | TypedExprKind::Ok(inner) | TypedExprKind::Err(inner) => {
            check_expr(inner, bindings, copy_structs, sink)
        }
        TypedExprKind::Tuple(items) | TypedExprKind::List(items) => {
            for item in items {
                check_expr(item, bindings, copy_structs, sink);
            }
        }
        TypedExprKind::EnumConstruct { payloads, .. } => {
            for payload in payloads {
                check_expr(payload, bindings, copy_structs, sink);
            }
        }
        TypedExprKind::Index { object, index } => {
            check_expr(object, bindings, copy_structs, sink);
            check_expr(index, bindings, copy_structs, sink);
        }
        TypedExprKind::Range { start, end, .. } => {
            check_expr(start, bindings, copy_structs, sink);
            check_expr(end, bindings, copy_structs, sink);
        }
        TypedExprKind::IfExpr {
            condition,
            then_expr,
            else_expr,
        } => {
            check_expr(condition, bindings, copy_structs, sink);
            let before = bindings.clone();
            let mut branches = vec![before.clone()];
            let mut then_state = before.clone();
            check_expr(then_expr, &mut then_state, copy_structs, sink);
            branches[0] = then_state;
            if let Some(else_expr) = else_expr {
                let mut else_state = before.clone();
                check_expr(else_expr, &mut else_state, copy_structs, sink);
                branches.push(else_state);
            } else {
                branches.push(before.clone());
            }
            merge_branch_states(bindings, &before, &branches);
        }
        TypedExprKind::MatchExpr { scrutinee, arms } => {
            check_expr(scrutinee, bindings, copy_structs, sink);
            let before = bindings.clone();
            let mut branches = Vec::with_capacity(arms.len());
            for arm in arms {
                let mut arm_state = before.clone();
                if let Some(guard) = &arm.guard {
                    check_expr(guard, &mut arm_state, copy_structs, sink);
                }
                check_stmts(&arm.body, &mut arm_state, copy_structs, sink);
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
                check_expr(value, bindings, copy_structs, sink);
            }
        }
        TypedExprKind::StringInterp(parts) => {
            for part in parts {
                if let crate::hir::items::TypedInterpPart::Expr(value) = part {
                    check_expr(value, bindings, copy_structs, sink);
                }
            }
        }
        TypedExprKind::IntLit(_)
        | TypedExprKind::FloatLit(_)
        | TypedExprKind::BoolLit(_)
        | TypedExprKind::CharLit(_)
        | TypedExprKind::StringLit(_)
        | TypedExprKind::None
        | TypedExprKind::Null
        | TypedExprKind::EnumVariant { .. }
        | TypedExprKind::Closure { .. }
        | TypedExprKind::LayoutOf { .. } => {}
    }
}

fn consume_expr(expr: &TypedExpr, bindings: &mut HashMap<String, BindingState>) {
    match &expr.kind {
        TypedExprKind::Ident(name) => {
            if let Some(state) = bindings.get_mut(name) {
                if !state.is_copy && state.moved_at.is_none() {
                    state.moved_at = Some(expr.span.clone());
                }
            }
        }
        TypedExprKind::Tuple(items) | TypedExprKind::List(items) => {
            for item in items {
                consume_expr(item, bindings);
            }
        }
        TypedExprKind::EnumConstruct { payloads, .. } => {
            for payload in payloads {
                consume_expr(payload, bindings);
            }
        }
        TypedExprKind::StructLit { fields, .. } => {
            for (_, value) in fields {
                consume_expr(value, bindings);
            }
        }
        TypedExprKind::Try(inner)
        | TypedExprKind::Some(inner)
        | TypedExprKind::Ok(inner)
        | TypedExprKind::Err(inner)
        | TypedExprKind::Spread(inner) => consume_expr(inner, bindings),
        TypedExprKind::Coalesce { left, right } => {
            let before = bindings.clone();
            let mut left_state = before.clone();
            consume_expr(left, &mut left_state);
            let mut right_state = left_state.clone();
            consume_expr(right, &mut right_state);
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
            consume_expr(then_expr, &mut then_state);
            branches[0] = then_state;
            if let Some(else_expr) = else_expr {
                let mut else_state = before.clone();
                consume_expr(else_expr, &mut else_state);
                branches.push(else_state);
            } else {
                branches.push(before.clone());
            }
            merge_branch_states(bindings, &before, &branches);
        }
        _ => {}
    }
}
