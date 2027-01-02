//! Type checker — produces a typed HIR from a resolved AST.
//!
//! Responsibilities (COMPILER_ARCHITECTURE.md §3):
//! - **Local type inference** within function bodies (TYPE_SYSTEM.md §13).
//!   Every function signature MUST be fully annotated; inference does not cross
//!   function boundaries (whole-program inference is explicitly out of scope).
//! - `Option<T>` / `Result<T, E>` flow analysis (including `?` lowering).
//! - Struct field access checking.
//! - Basic binary / unary operator type checking.
//!
//! ## Error codes
//!
//! | Code  | Meaning                                      |
//! |-------|----------------------------------------------|
//! | E0200 | Type and semantic validation error           |
//! | E0201 | Unknown identifier                           |
//! | E0202 | Missing return-type annotation on function   |
//! | E0203 | `?` applied to non-`Result`/`Option` type    |
//! | E0204 | Unknown struct field                         |
//! | E0205 | `break`/`continue` outside a loop              |
//! | E0210 | Bound UI surfaces are not yet executable       |
//! | E0211 | UI declarations require `import @ui`           |
//! | E0212 | Async shifts are not yet executable             |
//! | E0213 | `await` outside async execution                 |
//! | E0214 | `spawn`/`task_group` outside async task scope    |
//! | E0215 | Async shifts must be spawned                    |

use std::collections::{HashMap, HashSet};

use crate::ast::{
    self, BinOp, Block, Expr, FunctionBody, FunctionDecl, InterpPart, Item, Literal, MatchBody,
    Program, Stmt, StructField, TypeExpr, UnaryOp,
};
use crate::diagnostics::{Diagnostic, DiagnosticSink, Span};
use crate::hir;
use crate::hir::items::{
    Const, Enum, Function, Module, Static, Struct, Trait, TraitImplMethod as HirTraitImplMethod,
    TypedArm, TypedExpr, TypedExprKind, TypedInterpPart, TypedLit, TypedPattern, TypedStmt,
    TypedStmtKind,
};
use crate::hir::types::{Mode, Ty};

const MAX_GENERIC_SPECIALIZATIONS: usize = 256;

// ── Public entry point ────────────────────────────────────────────────────────

/// Run the type checker over a resolved [`Program`] and produce a [`hir::Module`].
///
/// Errors are emitted into `sink`. The returned `Module` may be partial if
/// type errors were found (best-effort recovery to surface as many errors as
/// possible in a single compilation).
pub fn typecheck(program: Program, sink: &mut DiagnosticSink) -> hir::Module {
    let mut checker = TypeChecker::new(sink);
    let module = checker.check_program(program);
    crate::borrowck::check_module(&module, sink);
    module
}

// ── Type checker state ────────────────────────────────────────────────────────

struct TypeChecker<'s> {
    sink: &'s mut DiagnosticSink,
    /// Maps type-level names (struct/enum) to their `Ty`.
    type_defs: HashMap<String, TypeDef>,
    /// Transparent type aliases, expanded when a type expression is lowered.
    type_aliases: HashMap<String, ast::TypeAliasDecl>,
    /// Maps trait names to their method signatures.
    trait_defs: HashMap<String, Vec<(String, (Vec<Ty>, Ty))>>,
    /// Trait methods whose receiver is explicitly declared as a `self` parameter.
    trait_method_explicit_self: HashSet<(String, String)>,
    /// Concrete trait implementations, used when checking generic bounds.
    trait_impls: Vec<(String, Ty)>,
    /// Methods with a concrete trait implementation, lowered to direct
    /// function symbols for statically resolved method calls.
    trait_impl_methods: Vec<TraitMethodImpl>,
    /// The concrete receiver currently being checked inside a trait impl.
    current_self_ty: Option<Ty>,
    /// Bounds active while type-checking a generic function body.
    current_generic_params: Vec<ast::GenericParam>,
    /// Type substitutions active while checking a specialized generic body.
    current_type_substitutions: HashMap<String, Ty>,
    /// Maps top-level function names to their signature `Ty::Fn(params, ret)`.
    fn_sigs: HashMap<String, (Vec<Ty>, Ty)>,
    /// Generic parameters declared on top-level functions.
    fn_generic_params: HashMap<String, Vec<ast::GenericParam>>,
    /// Generic function declarations used as specialization templates.
    generic_function_decls: HashMap<String, FunctionDecl>,
    /// Generic collection primitives are polymorphic builtins, not source
    /// templates; their type parameters are checked but never monomorphized.
    builtin_generic_functions: HashSet<String>,
    /// Queued concrete instantiations discovered while checking function bodies.
    specialization_requests: Vec<(String, HashMap<String, Ty>, String, Span)>,
    /// Maps a generic function and concrete type arguments to its HIR symbol.
    specialized_functions: HashMap<(String, Vec<Ty>), String>,
    next_specialization_id: usize,
    /// Compile-time effect category for callable declarations.
    fn_effects: HashMap<String, ast::FunctionEffect>,
    async_functions: HashSet<String>,
    current_effect: ast::FunctionEffect,
    await_allowed: bool,
    current_async: bool,
    task_group_depth: usize,
    spawn_target_span: Option<Span>,
    /// Maps top-level constants to their resolved types.
    const_types: HashMap<String, Ty>,
    /// Maps top-level statics to their declared types and mutability.
    static_types: HashMap<String, Ty>,
    mutable_statics: HashSet<String>,
    /// Maps enum variant names to (enum_name, payload_tys) for payload-less variants.
    enum_variants: HashMap<String, (String, Vec<Ty>)>,
    enum_variants_by_qualified: HashMap<(String, String), Vec<Ty>>,
    /// Maps payload-bearing enum variant names to their constructor signatures.
    enum_payload_variants: HashMap<String, (String, Vec<Ty>)>,
    enum_payload_variants_by_qualified: HashMap<(String, String), Vec<Ty>>,
    enum_payload_field_names_by_qualified: HashMap<(String, String), Vec<Option<String>>>,
    extern_functions: HashSet<String>,
    c_abi_functions: HashSet<String>,
    unsafe_depth: usize,
    lvalue_depth: usize,
    /// Loop-nesting depth, for validating `break`/`continue`. Reset on
    /// every function entry (a `break` inside a nested `fn` does not see
    /// the outer loop); match arms do not touch it (transparent).
    loop_depth: usize,
    ui_provider_enabled: bool,
    ui_model_names: HashSet<String>,
    ui_surfaces: HashMap<String, UiSurfaceSignature>,
    ui_copy_structs: HashSet<String>,
}

/// A collected type definition used for field resolution.
#[derive(Clone, Debug)]
enum TypeDef {
    Struct(Vec<(String, Ty)>),
    Enum(Vec<(String, Vec<Ty>)>),
}

#[derive(Clone, Copy)]
enum UiPropertyType {
    Int,
    Float,
    Bool,
    String,
    Space,
    Tone,
    Projection,
    IconName,
    AssetRef,
    Choices,
}

struct UiPropertySpec {
    name: &'static str,
    ty: UiPropertyType,
    optional: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UiChildren {
    Leaf,
    Many,
    One,
    KeyedRows,
}

struct UiComponentSpec {
    properties: Vec<UiPropertySpec>,
    children: UiChildren,
    events: &'static [&'static str],
}

fn ui_prop(name: &'static str, ty: UiPropertyType, optional: bool) -> UiPropertySpec {
    UiPropertySpec { name, ty, optional }
}

fn ui_component_spec(name: &str) -> Option<UiComponentSpec> {
    use UiChildren::{KeyedRows, Leaf, Many, One};
    use UiPropertyType::{AssetRef, Bool, Choices, Float, IconName, Int, Space, String, Tone};

    let (properties, children, events) = match name {
        "column" | "row" => (
            vec![ui_prop("gap", Space, true), ui_prop("padding", Space, true)],
            Many,
            &[][..],
        ),
        "grid" => (
            vec![ui_prop("columns", Int, false), ui_prop("gap", Space, true)],
            Many,
            &[][..],
        ),
        "stack" => (vec![], Many, &[][..]),
        "scroll" => (vec![], One, &[][..]),
        "lazy_column" => (vec![ui_prop("gap", Space, true)], KeyedRows, &[][..]),
        "card" => (vec![ui_prop("padding", Space, true)], Many, &[][..]),
        "spacer" => (vec![ui_prop("size", Float, true)], Leaf, &[][..]),
        "positioned" => (
            vec![ui_prop("x", Float, false), ui_prop("y", Float, false)],
            One,
            &[][..],
        ),
        "canvas" => (
            vec![
                ui_prop("width", Float, false),
                ui_prop("height", Float, false),
                ui_prop("label", String, false),
            ],
            Leaf,
            &["tap", "pointer_move"][..],
        ),
        "text" => (
            vec![ui_prop("value", String, false), ui_prop("tone", Tone, true)],
            Leaf,
            &[][..],
        ),
        "heading" => (
            vec![ui_prop("value", String, false), ui_prop("level", Int, true)],
            Leaf,
            &[][..],
        ),
        "paragraph" => (vec![ui_prop("value", String, false)], Leaf, &[][..]),
        "icon" => (
            vec![
                ui_prop("name", IconName, false),
                ui_prop("label", String, true),
            ],
            Leaf,
            &[][..],
        ),
        "image" => (
            vec![
                ui_prop("source", AssetRef, false),
                ui_prop("alt", String, false),
                ui_prop("width", Float, true),
                ui_prop("height", Float, true),
            ],
            Leaf,
            &[][..],
        ),
        "divider" => (vec![], Leaf, &[][..]),
        "progress" => (
            vec![
                ui_prop("value", Float, true),
                ui_prop("label", String, true),
            ],
            Leaf,
            &[][..],
        ),
        "button" => (
            vec![
                ui_prop("label", String, false),
                ui_prop("enabled", Bool, true),
            ],
            Leaf,
            &["tap", "focus_change"][..],
        ),
        "text_field" => (
            vec![
                ui_prop("value", String, false),
                ui_prop("label", String, false),
                ui_prop("enabled", Bool, true),
                ui_prop("placeholder", String, true),
            ],
            Leaf,
            &["change", "submit", "focus_change"][..],
        ),
        "text_area" => (
            vec![
                ui_prop("value", String, false),
                ui_prop("label", String, false),
                ui_prop("enabled", Bool, true),
                ui_prop("rows", Int, true),
                ui_prop("placeholder", String, true),
            ],
            Leaf,
            &["change", "focus_change"][..],
        ),
        "check_box" | "switch" => (
            vec![
                ui_prop("checked", Bool, false),
                ui_prop("label", String, false),
                ui_prop("enabled", Bool, true),
            ],
            Leaf,
            &["change", "focus_change"][..],
        ),
        "radio_button" => (
            vec![
                ui_prop("selected", Bool, false),
                ui_prop("label", String, false),
                ui_prop("enabled", Bool, true),
            ],
            Leaf,
            &["change", "focus_change"][..],
        ),
        "slider" => (
            vec![
                ui_prop("value", Float, false),
                ui_prop("min", Float, false),
                ui_prop("max", Float, false),
                ui_prop("label", String, false),
                ui_prop("step", Float, true),
                ui_prop("enabled", Bool, true),
            ],
            Leaf,
            &["change", "focus_change"][..],
        ),
        "select" => (
            vec![
                ui_prop("value", String, false),
                ui_prop("options", Choices, false),
                ui_prop("label", String, false),
                ui_prop("enabled", Bool, true),
            ],
            Leaf,
            &["change", "focus_change"][..],
        ),
        "dialog" => (
            vec![
                ui_prop("open", Bool, false),
                ui_prop("title", String, false),
            ],
            Many,
            &["change"][..],
        ),
        _ => return None,
    };
    let mut properties = properties;
    properties.push(ui_prop("projection", UiPropertyType::Projection, true));
    Some(UiComponentSpec {
        properties,
        children,
        events,
    })
}

struct UiSurfaceSignature {
    params: Vec<(String, Ty)>,
}

fn ui_copy_eligible(ty: &Ty, copy_structs: &HashSet<String>) -> bool {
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
        Ty::Option(inner) => ui_copy_eligible(inner, copy_structs),
        Ty::Result(ok, err) => {
            ui_copy_eligible(ok, copy_structs) && ui_copy_eligible(err, copy_structs)
        }
        Ty::FixedArray(inner, _) => ui_copy_eligible(inner, copy_structs),
        Ty::Tuple(items) => items
            .iter()
            .all(|item| ui_copy_eligible(item, copy_structs)),
        Ty::Named(name, _) => {
            name == "Ptr" || is_ui_token_family(name) || copy_structs.contains(name)
        }
        Ty::List(_)
        | Ty::Reference(_, true)
        | Ty::Unknown
        | Ty::Error
        | Ty::TaskHandle(_)
        | Ty::Fn(_, _) => false,
    }
}

fn alias_references(
    ty: &TypeExpr,
    alias_names: &HashSet<String>,
    shadowed: &HashSet<String>,
    references: &mut HashSet<String>,
) {
    match ty {
        TypeExpr::Named(name, args, _) => {
            if alias_names.contains(name) && !shadowed.contains(name) {
                references.insert(name.clone());
            }
            for arg in args {
                alias_references(arg, alias_names, shadowed, references);
            }
        }
        TypeExpr::Tuple(items, _) => {
            for item in items {
                alias_references(item, alias_names, shadowed, references);
            }
        }
        TypeExpr::Collection(inner, _)
        | TypeExpr::FixedArray(inner, _, _)
        | TypeExpr::Pointer(inner, _, _)
        | TypeExpr::Reference(inner, _, _) => {
            alias_references(inner, alias_names, shadowed, references);
        }
        TypeExpr::Function(params, result, _) | TypeExpr::CFunction(params, result, _) => {
            for param in params {
                alias_references(param, alias_names, shadowed, references);
            }
            alias_references(result, alias_names, shadowed, references);
        }
    }
}

fn find_alias_cycle(
    name: &str,
    aliases: &HashMap<String, ast::TypeAliasDecl>,
    alias_names: &HashSet<String>,
    visiting: &mut Vec<String>,
    visited: &mut HashSet<String>,
) -> Option<Vec<String>> {
    if let Some(start) = visiting.iter().position(|active| active == name) {
        return Some(visiting[start..].to_vec());
    }
    if !visited.insert(name.to_string()) {
        return None;
    }
    let alias = aliases.get(name)?;
    let shadowed: HashSet<String> = alias
        .generic_params
        .iter()
        .map(|param| param.name.clone())
        .collect();
    let mut references = HashSet::new();
    alias_references(&alias.target, alias_names, &shadowed, &mut references);
    visiting.push(name.to_string());
    let mut references: Vec<String> = references.into_iter().collect();
    references.sort();
    for reference in references {
        if let Some(cycle) = find_alias_cycle(&reference, aliases, alias_names, visiting, visited) {
            return Some(cycle);
        }
    }
    visiting.pop();
    None
}

fn collect_const_dependencies(
    expr: &Expr,
    const_names: &HashSet<String>,
    unit_variants: &HashSet<String>,
    payload_variants: &HashSet<String>,
) -> Option<Vec<String>> {
    fn children<'a>(
        expressions: impl IntoIterator<Item = &'a Expr>,
        const_names: &HashSet<String>,
        unit_variants: &HashSet<String>,
        payload_variants: &HashSet<String>,
    ) -> Option<Vec<String>> {
        let mut dependencies = Vec::new();
        for expression in expressions {
            dependencies.extend(collect_const_dependencies(
                expression,
                const_names,
                unit_variants,
                payload_variants,
            )?);
        }
        Some(dependencies)
    }

    match expr {
        Expr::Literal(_, _) => Some(Vec::new()),
        Expr::Ident(name, _) if const_names.contains(name) => Some(vec![name.clone()]),
        Expr::Ident(name, _) if unit_variants.contains(name) || name == "None" => Some(Vec::new()),
        Expr::Call(call) => {
            let Expr::Ident(name, _) = call.callee.as_ref() else {
                return None;
            };
            if call.trailing_block.is_some()
                || !(matches!(name.as_str(), "Some" | "Ok" | "Err")
                    || payload_variants.contains(name))
            {
                return None;
            }
            children(
                call.args.iter().map(|arg| &arg.value),
                const_names,
                unit_variants,
                payload_variants,
            )
        }
        Expr::Member(member) => {
            collect_const_dependencies(&member.object, const_names, unit_variants, payload_variants)
        }
        Expr::Index(index) => children(
            [&*index.object, &*index.index],
            const_names,
            unit_variants,
            payload_variants,
        ),
        Expr::BinOp(binary) => children(
            [&*binary.left, &*binary.right],
            const_names,
            unit_variants,
            payload_variants,
        ),
        Expr::UnaryOp(unary)
            if matches!(
                unary.op,
                ast::UnaryOp::Neg | ast::UnaryOp::Not | ast::UnaryOp::BitNot
            ) =>
        {
            collect_const_dependencies(&unary.operand, const_names, unit_variants, payload_variants)
        }
        Expr::Cast(cast) => collect_const_dependencies(
            &cast.expression,
            const_names,
            unit_variants,
            payload_variants,
        ),
        Expr::Range(range) => children(
            [&*range.start, &*range.end],
            const_names,
            unit_variants,
            payload_variants,
        ),
        Expr::StringInterp(interpolation) => {
            let mut dependencies = Vec::new();
            for part in &interpolation.parts {
                if let ast::InterpPart::Expr(expression) = part {
                    dependencies.extend(collect_const_dependencies(
                        expression,
                        const_names,
                        unit_variants,
                        payload_variants,
                    )?);
                }
            }
            Some(dependencies)
        }
        Expr::StructLit(struct_lit) => {
            let mut dependencies = Vec::new();
            for field in &struct_lit.fields {
                match field {
                    ast::StructField::Named(_, expression) => {
                        dependencies.extend(collect_const_dependencies(
                            expression,
                            const_names,
                            unit_variants,
                            payload_variants,
                        )?)
                    }
                    ast::StructField::Spread(_) => return None,
                }
            }
            Some(dependencies)
        }
        Expr::ListLit(list) => children(
            list.elements.iter(),
            const_names,
            unit_variants,
            payload_variants,
        ),
        Expr::Tuple(elements, _) => children(
            elements.iter(),
            const_names,
            unit_variants,
            payload_variants,
        ),
        Expr::Ident(_, _)
        | Expr::Try(_)
        | Expr::Closure(_)
        | Expr::If(_)
        | Expr::Route(_)
        | Expr::Spread(_)
        | Expr::UnaryOp(_) => None,
    }
}

fn order_constants(
    constants: Vec<Const>,
    dependencies: Vec<Vec<String>>,
) -> (Vec<Const>, Option<usize>) {
    fn visit(
        index: usize,
        indices: &HashMap<String, usize>,
        dependencies: &[Vec<String>],
        states: &mut [u8],
        order: &mut Vec<usize>,
        cycle: &mut Option<usize>,
    ) {
        if states[index] == 2 {
            return;
        }
        if states[index] == 1 {
            cycle.get_or_insert(index);
            return;
        }
        states[index] = 1;
        for dependency in &dependencies[index] {
            if let Some(&dependency_index) = indices.get(dependency) {
                visit(
                    dependency_index,
                    indices,
                    dependencies,
                    states,
                    order,
                    cycle,
                );
            }
        }
        states[index] = 2;
        order.push(index);
    }

    let indices = constants
        .iter()
        .enumerate()
        .map(|(index, constant)| (constant.name.clone(), index))
        .collect::<HashMap<_, _>>();
    let mut states = vec![0; constants.len()];
    let mut order = Vec::with_capacity(constants.len());
    let mut cycle = None;
    for index in 0..constants.len() {
        visit(
            index,
            &indices,
            &dependencies,
            &mut states,
            &mut order,
            &mut cycle,
        );
    }
    (
        order
            .into_iter()
            .map(|index| constants[index].clone())
            .collect(),
        cycle,
    )
}

fn collect_ui_pulses(
    functions: &[Function],
    pulse_spans: &HashMap<String, Span>,
    model_names: &HashSet<String>,
    sink: &mut DiagnosticSink,
) -> Vec<hir::items::UiPulse> {
    fn visit_expr(
        expr: &TypedExpr,
        model_params: &HashSet<String>,
        pulse_names: &HashSet<String>,
        fields: &mut HashSet<hir::items::UiPulseDependency>,
        calls: &mut HashSet<String>,
    ) {
        let visit = |expr: &TypedExpr,
                     fields: &mut HashSet<hir::items::UiPulseDependency>,
                     calls: &mut HashSet<String>| {
            visit_expr(expr, model_params, pulse_names, fields, calls)
        };
        match &expr.kind {
            TypedExprKind::Call { callee, args } => {
                if let TypedExprKind::Ident(name) = &callee.kind {
                    if pulse_names.contains(name) {
                        calls.insert(name.clone());
                    }
                }
                visit(callee, fields, calls);
                for arg in args {
                    visit(arg, fields, calls);
                }
            }
            TypedExprKind::Member { object, field } => {
                if let TypedExprKind::Ident(model) = &object.kind {
                    if model_params.contains(model) {
                        fields.insert(hir::items::UiPulseDependency {
                            model: model.clone(),
                            field: field.clone(),
                        });
                    }
                }
                visit(object, fields, calls);
            }
            TypedExprKind::BinOp { left, right, .. } => {
                visit(left, fields, calls);
                visit(right, fields, calls);
            }
            TypedExprKind::UnaryOp { operand, .. }
            | TypedExprKind::Cast(operand)
            | TypedExprKind::Try(operand)
            | TypedExprKind::Spread(operand) => visit(operand, fields, calls),
            TypedExprKind::Some(value) | TypedExprKind::Ok(value) | TypedExprKind::Err(value) => {
                visit(value, fields, calls)
            }
            TypedExprKind::Coalesce { left, right } => {
                visit(left, fields, calls);
                visit(right, fields, calls);
            }
            TypedExprKind::StringInterp(parts) => {
                for part in parts {
                    if let TypedInterpPart::Expr(value) = part {
                        visit(value, fields, calls);
                    }
                }
            }
            TypedExprKind::Tuple(items) | TypedExprKind::List(items) => {
                for item in items {
                    visit(item, fields, calls);
                }
            }
            TypedExprKind::Index { object, index } => {
                visit(object, fields, calls);
                visit(index, fields, calls);
            }
            TypedExprKind::Range { start, end, .. } => {
                visit(start, fields, calls);
                visit(end, fields, calls);
            }
            TypedExprKind::IfExpr {
                condition,
                then_expr,
                else_expr,
            } => {
                visit(condition, fields, calls);
                visit(then_expr, fields, calls);
                if let Some(value) = else_expr {
                    visit(value, fields, calls);
                }
            }
            TypedExprKind::MatchExpr { scrutinee, arms } => {
                visit(scrutinee, fields, calls);
                for arm in arms {
                    if let Some(guard) = &arm.guard {
                        visit(guard, fields, calls);
                    }
                    visit_stmts(&arm.body, model_params, pulse_names, fields, calls);
                }
            }
            TypedExprKind::EnumConstruct { payloads, .. } => {
                for payload in payloads {
                    visit(payload, fields, calls);
                }
            }
            TypedExprKind::StructLit { fields: values, .. } => {
                for (_, value) in values {
                    visit(value, fields, calls);
                }
            }
            TypedExprKind::Closure { body, .. } => visit(body, fields, calls),
            TypedExprKind::IntLit(_)
            | TypedExprKind::FloatLit(_)
            | TypedExprKind::BoolLit(_)
            | TypedExprKind::CharLit(_)
            | TypedExprKind::StringLit(_)
            | TypedExprKind::None
            | TypedExprKind::Null
            | TypedExprKind::Ident(_)
            | TypedExprKind::LayoutOf { .. }
            | TypedExprKind::EnumVariant { .. }
            | TypedExprKind::UiToken { .. } => {}
        }
    }

    fn visit_stmts(
        stmts: &[TypedStmt],
        model_params: &HashSet<String>,
        pulse_names: &HashSet<String>,
        fields: &mut HashSet<hir::items::UiPulseDependency>,
        calls: &mut HashSet<String>,
    ) {
        for stmt in stmts {
            match &stmt.kind {
                TypedStmtKind::Let { value, .. }
                | TypedStmtKind::Var { value, .. }
                | TypedStmtKind::Decl { value, .. }
                | TypedStmtKind::Expr(value)
                | TypedStmtKind::Defer(value) => {
                    visit_expr(value, model_params, pulse_names, fields, calls)
                }
                TypedStmtKind::Return(value) | TypedStmtKind::Break(value) => {
                    if let Some(value) = value {
                        visit_expr(value, model_params, pulse_names, fields, calls);
                    }
                }
                TypedStmtKind::Assign { target, value, .. } => {
                    visit_expr(target, model_params, pulse_names, fields, calls);
                    visit_expr(value, model_params, pulse_names, fields, calls);
                }
                TypedStmtKind::If {
                    condition,
                    then_body,
                    else_body,
                } => {
                    visit_expr(condition, model_params, pulse_names, fields, calls);
                    visit_stmts(then_body, model_params, pulse_names, fields, calls);
                    if let Some(body) = else_body {
                        visit_stmts(body, model_params, pulse_names, fields, calls);
                    }
                }
                TypedStmtKind::While { condition, body } => {
                    visit_expr(condition, model_params, pulse_names, fields, calls);
                    visit_stmts(body, model_params, pulse_names, fields, calls);
                }
                TypedStmtKind::Loop { body }
                | TypedStmtKind::Unsafe(body)
                | TypedStmtKind::TaskGroup(body) => {
                    visit_stmts(body, model_params, pulse_names, fields, calls);
                }
                TypedStmtKind::For { iterable, body, .. } => {
                    visit_expr(iterable, model_params, pulse_names, fields, calls);
                    visit_stmts(body, model_params, pulse_names, fields, calls);
                }
                TypedStmtKind::Match { scrutinee, arms } => {
                    visit_expr(scrutinee, model_params, pulse_names, fields, calls);
                    for arm in arms {
                        if let Some(guard) = &arm.guard {
                            visit_expr(guard, model_params, pulse_names, fields, calls);
                        }
                        visit_stmts(&arm.body, model_params, pulse_names, fields, calls);
                    }
                }
                TypedStmtKind::Continue => {}
            }
        }
    }

    let pulse_names = pulse_spans.keys().cloned().collect::<HashSet<_>>();
    let mut direct_fields = HashMap::new();
    let mut calls = HashMap::new();
    for function in functions {
        if !pulse_names.contains(&function.name) {
            continue;
        }
        let model_params = function
            .params
            .iter()
            .filter_map(|(name, ty)| match ty {
                Ty::Named(model, _) if model_names.contains(model) => Some(name.clone()),
                _ => None,
            })
            .collect::<HashSet<_>>();
        let mut fields = HashSet::new();
        let mut callees = HashSet::new();
        visit_stmts(
            &function.body,
            &model_params,
            &pulse_names,
            &mut fields,
            &mut callees,
        );
        direct_fields.insert(function.name.clone(), fields);
        calls.insert(function.name.clone(), callees);
    }

    fn resolve(
        name: &str,
        direct_fields: &HashMap<String, HashSet<hir::items::UiPulseDependency>>,
        calls: &HashMap<String, HashSet<String>>,
        state: &mut HashMap<String, u8>,
        cache: &mut HashMap<String, HashSet<hir::items::UiPulseDependency>>,
        cycle: &mut Option<String>,
    ) -> HashSet<hir::items::UiPulseDependency> {
        match state.get(name).copied().unwrap_or(0) {
            2 => return cache.get(name).cloned().unwrap_or_default(),
            1 => {
                cycle.get_or_insert_with(|| name.to_string());
                return HashSet::new();
            }
            _ => {}
        }
        state.insert(name.to_string(), 1);
        let mut dependencies = direct_fields.get(name).cloned().unwrap_or_default();
        for callee in calls.get(name).into_iter().flatten() {
            dependencies.extend(resolve(callee, direct_fields, calls, state, cache, cycle));
        }
        state.insert(name.to_string(), 2);
        cache.insert(name.to_string(), dependencies.clone());
        dependencies
    }

    let mut state = HashMap::new();
    let mut cache = HashMap::new();
    let mut output = Vec::new();
    let mut names = pulse_names.into_iter().collect::<Vec<_>>();
    names.sort();
    for name in names {
        let mut cycle = None;
        let dependencies = resolve(
            &name,
            &direct_fields,
            &calls,
            &mut state,
            &mut cache,
            &mut cycle,
        );
        if let Some(cycle_name) = cycle {
            if let Some(span) = pulse_spans.get(&cycle_name) {
                sink.emit(
                    Diagnostic::error(format!("UI pulse dependency cycle includes `{cycle_name}`"))
                        .with_span(span.clone(), "pulse cycle")
                        .with_code("E0200"),
                );
            }
        }
        let mut dependencies = dependencies.into_iter().collect::<Vec<_>>();
        dependencies
            .sort_by(|left, right| (&left.model, &left.field).cmp(&(&right.model, &right.field)));
        output.push(hir::items::UiPulse {
            name: name.clone(),
            dependencies,
            span: pulse_spans[&name].clone(),
        });
    }
    output
}

#[derive(Clone)]
struct TraitMethodImpl {
    trait_name: String,
    receiver_ty: Ty,
    method_name: String,
    function_name: String,
    effect: ast::FunctionEffect,
    self_param_ty: Ty,
    params: Vec<Ty>,
    return_ty: Ty,
}

fn substitute_trait_self(ty: &Ty, receiver_ty: &Ty) -> Ty {
    match ty {
        Ty::Named(name, _) if name == "Self" => receiver_ty.clone(),
        Ty::Named(name, args) => Ty::Named(
            name.clone(),
            args.iter()
                .map(|arg| substitute_trait_self(arg, receiver_ty))
                .collect(),
        ),
        Ty::Pointer(inner, is_mut) => {
            Ty::Pointer(Box::new(substitute_trait_self(inner, receiver_ty)), *is_mut)
        }
        Ty::Reference(inner, is_mut) => {
            Ty::Reference(Box::new(substitute_trait_self(inner, receiver_ty)), *is_mut)
        }
        Ty::Option(inner) => Ty::Option(Box::new(substitute_trait_self(inner, receiver_ty))),
        Ty::Result(ok, err) => Ty::Result(
            Box::new(substitute_trait_self(ok, receiver_ty)),
            Box::new(substitute_trait_self(err, receiver_ty)),
        ),
        Ty::List(inner) => Ty::List(Box::new(substitute_trait_self(inner, receiver_ty))),
        Ty::Tuple(items) => Ty::Tuple(
            items
                .iter()
                .map(|item| substitute_trait_self(item, receiver_ty))
                .collect(),
        ),
        Ty::Fn(params, ret) => Ty::Fn(
            params
                .iter()
                .map(|param| substitute_trait_self(param, receiver_ty))
                .collect(),
            Box::new(substitute_trait_self(ret, receiver_ty)),
        ),
        primitive => primitive.clone(),
    }
}

fn is_pure_builtin(name: &str) -> bool {
    matches!(
        name,
        "to_string"
            | "to_int"
            | "to_float"
            | "json_quote_builtin"
            | "json_object_string_pair_builtin"
            | "json_serialize_builtin"
            | "abs"
            | "min"
            | "max"
            | "list_append_builtin"
    )
}

fn is_pure_method(name: &str) -> bool {
    matches!(
        name,
        "trim"
            | "trim_start"
            | "trim_end"
            | "to_lowercase"
            | "to_uppercase"
            | "contains"
            | "starts_with"
            | "ends_with"
            | "is_empty"
            | "len"
            | "clone"
            | "abs"
            | "floor"
            | "ceil"
            | "round"
            | "sqrt"
    )
}

fn infer_method_effects(
    methods: &[FunctionDecl],
    function_effects: &HashMap<String, ast::FunctionEffect>,
    enum_variants: &HashSet<String>,
    mutable_statics: &HashSet<String>,
) -> Vec<ast::FunctionEffect> {
    let mut methods_by_name = HashMap::<String, Vec<usize>>::new();
    for (index, method) in methods.iter().enumerate() {
        methods_by_name
            .entry(method.name.clone())
            .or_default()
            .push(index);
    }

    let mut effects = vec![ast::FunctionEffect::Pure; methods.len()];
    loop {
        let inferred = methods
            .iter()
            .map(|method| {
                let may_effect = match &method.body {
                    FunctionBody::Block(block) => block_may_effect(
                        block,
                        function_effects,
                        &methods_by_name,
                        &effects,
                        enum_variants,
                        mutable_statics,
                    ),
                    FunctionBody::Expr(expr) => expr_may_effect(
                        expr,
                        function_effects,
                        &methods_by_name,
                        &effects,
                        enum_variants,
                        mutable_statics,
                    ),
                };
                if may_effect {
                    ast::FunctionEffect::Effectful
                } else {
                    ast::FunctionEffect::Pure
                }
            })
            .collect::<Vec<_>>();
        if inferred == effects {
            return inferred;
        }
        effects = inferred;
    }
}

fn block_may_effect(
    block: &ast::Block,
    function_effects: &HashMap<String, ast::FunctionEffect>,
    methods_by_name: &HashMap<String, Vec<usize>>,
    method_effects: &[ast::FunctionEffect],
    enum_variants: &HashSet<String>,
    mutable_statics: &HashSet<String>,
) -> bool {
    block.stmts.iter().any(|stmt| {
        stmt_may_effect(
            stmt,
            function_effects,
            methods_by_name,
            method_effects,
            enum_variants,
            mutable_statics,
        )
    })
}

fn stmt_may_effect(
    stmt: &ast::Stmt,
    function_effects: &HashMap<String, ast::FunctionEffect>,
    methods_by_name: &HashMap<String, Vec<usize>>,
    method_effects: &[ast::FunctionEffect],
    enum_variants: &HashSet<String>,
    mutable_statics: &HashSet<String>,
) -> bool {
    let expr = |expr: &ast::Expr| {
        expr_may_effect(
            expr,
            function_effects,
            methods_by_name,
            method_effects,
            enum_variants,
            mutable_statics,
        )
    };
    let block = |block: &ast::Block| {
        block_may_effect(
            block,
            function_effects,
            methods_by_name,
            method_effects,
            enum_variants,
            mutable_statics,
        )
    };
    match stmt {
        ast::Stmt::Let(binding) => expr(&binding.value),
        ast::Stmt::Var(binding) => expr(&binding.value),
        ast::Stmt::State(_)
        | ast::Stmt::Task(_)
        | ast::Stmt::TaskGroup(_)
        | ast::Stmt::Unsafe(_) => true,
        ast::Stmt::Assign(assignment) => {
            expr(&assignment.target)
                || expr(&assignment.value)
                || expr_contains_deref(&assignment.target)
                || matches!(&assignment.target, ast::Expr::Ident(name, _) if mutable_statics.contains(name))
        }
        ast::Stmt::Expr(value) => expr(value),
        ast::Stmt::Return(value) => value.value.as_ref().is_some_and(expr),
        ast::Stmt::Break(value) => value.value.as_ref().is_some_and(expr),
        ast::Stmt::Continue(_) | ast::Stmt::BareField(_) => false,
        ast::Stmt::UiEvent(_) => true,
        ast::Stmt::Defer(value) => expr(&value.value),
        ast::Stmt::If(value) => {
            expr(&value.condition)
                || block(&value.then_block)
                || value
                    .else_if_clauses
                    .iter()
                    .any(|(condition, body)| expr(condition) || block(body))
                || value.else_block.as_ref().is_some_and(block)
        }
        ast::Stmt::While(value) => expr(&value.condition) || block(&value.body),
        ast::Stmt::Loop(value) => block(&value.body),
        ast::Stmt::For(value) => expr(&value.iterable) || block(&value.body),
        ast::Stmt::UiFor(value) => expr(&value.iterable) || expr(&value.key) || block(&value.body),
        ast::Stmt::UiField(value) => expr(&value.value),
        ast::Stmt::Match(value) => {
            expr(&value.scrutinee)
                || value.arms.iter().any(|arm| {
                    arm.guard.as_ref().is_some_and(expr)
                        || match &arm.body {
                            MatchBody::Block(body) => block(body),
                            MatchBody::Expr(result) => expr(result),
                        }
                })
        }
        ast::Stmt::Function(_) => false,
        ast::Stmt::Struct(_) => false,
        ast::Stmt::Decl(value) => expr(&value.value),
    }
}

fn expr_may_effect(
    expr: &ast::Expr,
    function_effects: &HashMap<String, ast::FunctionEffect>,
    methods_by_name: &HashMap<String, Vec<usize>>,
    method_effects: &[ast::FunctionEffect],
    enum_variants: &HashSet<String>,
    mutable_statics: &HashSet<String>,
) -> bool {
    let nested = |expr: &ast::Expr| {
        expr_may_effect(
            expr,
            function_effects,
            methods_by_name,
            method_effects,
            enum_variants,
            mutable_statics,
        )
    };
    match expr {
        ast::Expr::Literal(_, _) => false,
        ast::Expr::Ident(name, _) => mutable_statics.contains(name),
        ast::Expr::Call(call) => {
            let call_may_effect = match call.callee.as_ref() {
                ast::Expr::Ident(name, _) => {
                    !enum_variants.contains(name)
                        && function_effects.get(name) != Some(&ast::FunctionEffect::Pure)
                }
                ast::Expr::Member(member) => {
                    let name = &member.field;
                    let method_is_pure = methods_by_name.get(name).map_or_else(
                        || is_pure_method(name),
                        |indices| {
                            indices
                                .iter()
                                .all(|index| method_effects[*index] == ast::FunctionEffect::Pure)
                        },
                    );
                    !enum_variants.contains(name) && !method_is_pure || nested(&member.object)
                }
                other => nested(other) || true,
            };
            call_may_effect
                || call.args.iter().any(|arg| nested(&arg.value))
                || call.trailing_block.as_ref().is_some_and(|body| {
                    block_may_effect(
                        body,
                        function_effects,
                        methods_by_name,
                        method_effects,
                        enum_variants,
                        mutable_statics,
                    )
                })
        }
        ast::Expr::Member(member) => nested(&member.object),
        ast::Expr::Index(index) => nested(&index.object) || nested(&index.index),
        ast::Expr::BinOp(binary) => nested(&binary.left) || nested(&binary.right),
        ast::Expr::UnaryOp(unary) => {
            matches!(
                unary.op,
                UnaryOp::Await
                    | UnaryOp::Spawn
                    | UnaryOp::Deref
                    | UnaryOp::RawAddressOf
                    | UnaryOp::RawAddressOfMut
            ) || nested(&unary.operand)
        }
        ast::Expr::Cast(cast) => nested(&cast.expression),
        ast::Expr::Try(try_expr) => nested(&try_expr.expr),
        ast::Expr::Range(range) => nested(&range.start) || nested(&range.end),
        ast::Expr::StringInterp(interpolation) => interpolation
            .parts
            .iter()
            .any(|part| matches!(part, InterpPart::Expr(expression) if nested(expression))),
        ast::Expr::StructLit(structure) => structure.fields.iter().any(|field| match field {
            StructField::Named(_, value) => nested(value),
            StructField::Spread(value) => nested(value),
        }),
        ast::Expr::ListLit(list) => list.elements.iter().any(nested),
        ast::Expr::Tuple(items, _) => items.iter().any(nested),
        ast::Expr::Closure(_) => false,
        ast::Expr::If(if_expr) => {
            nested(&if_expr.condition)
                || block_may_effect(
                    &if_expr.then_block,
                    function_effects,
                    methods_by_name,
                    method_effects,
                    enum_variants,
                    mutable_statics,
                )
                || if_expr.else_block.as_ref().is_some_and(|body| {
                    block_may_effect(
                        body,
                        function_effects,
                        methods_by_name,
                        method_effects,
                        enum_variants,
                        mutable_statics,
                    )
                })
        }
        ast::Expr::Route(route) => {
            nested(&route.scrutinee)
                || route.arms.iter().any(|arm| {
                    arm.guard.as_ref().is_some_and(nested)
                        || match &arm.body {
                            MatchBody::Block(body) => block_may_effect(
                                body,
                                function_effects,
                                methods_by_name,
                                method_effects,
                                enum_variants,
                                mutable_statics,
                            ),
                            MatchBody::Expr(result) => nested(result),
                        }
                })
        }
        ast::Expr::Spread(spread) => nested(&spread.expr),
    }
}

fn expr_contains_deref(expr: &Expr) -> bool {
    match expr {
        Expr::UnaryOp(unary) => unary.op == UnaryOp::Deref || expr_contains_deref(&unary.operand),
        Expr::Member(member) => expr_contains_deref(&member.object),
        Expr::Index(index) => {
            expr_contains_deref(&index.object) || expr_contains_deref(&index.index)
        }
        _ => false,
    }
}

fn is_c_abi_type(ty: &Ty, allow_unit: bool) -> bool {
    match ty {
        // Strings cross as opaque pointers to runtime headers, not as C
        // `char *`; callers must use the runtime's string interop helpers.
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
        | Ty::String => true,
        Ty::Unit => allow_unit,
        Ty::Pointer(_, _) => true,
        Ty::Named(name, args) if name == "Ptr" => args.len() == 1,
        Ty::Named(name, args) if name == "CFunction" && args.len() == 1 => {
            matches!(&args[0], Ty::Fn(params, ret)
                if params.iter().all(|param| is_c_abi_type(param, false))
                    && is_c_abi_type(ret, true))
        }
        _ => false,
    }
}

fn has_supported_c_abi_spelling(ty: &TypeExpr, allow_unit: bool, allow_string: bool) -> bool {
    match ty {
        TypeExpr::Named(name, args, _) if args.is_empty() => {
            matches!(
                name.as_str(),
                "Int"
                    | "Int8"
                    | "Int16"
                    | "Int32"
                    | "Int64"
                    | "UInt"
                    | "UInt8"
                    | "UInt16"
                    | "UInt32"
                    | "UInt64"
                    | "Float"
                    | "Float32"
                    | "Float64"
                    | "Bool"
                    | "Char"
            ) || (allow_unit && matches!(name.as_str(), "Unit"))
                || (allow_string && name == "String")
        }
        TypeExpr::Named(name, args, _) if name == "Ptr" => args.len() == 1,
        TypeExpr::Pointer(_, _, _) => true,
        TypeExpr::CFunction(params, ret, _) => {
            params
                .iter()
                .all(|param| has_supported_c_abi_spelling(param, false, false))
                && has_supported_c_abi_spelling(ret, true, false)
        }
        _ => false,
    }
}

fn is_export_c_abi_type(ty: &Ty, allow_unit: bool) -> bool {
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
        | Ty::Char => true,
        Ty::Unit => allow_unit,
        Ty::Pointer(_, _) => true,
        Ty::Named(name, args) if name == "Ptr" => args.len() == 1,
        Ty::Named(name, args) if name == "CFunction" && args.len() == 1 => {
            matches!(&args[0], Ty::Fn(params, ret)
                if params.iter().all(|param| is_export_c_abi_type(param, false))
                    && is_export_c_abi_type(ret, true))
        }
        _ => false,
    }
}

fn callable_signature(ty: &Ty) -> Option<(&[Ty], &Ty)> {
    match ty {
        Ty::Fn(params, ret) => Some((params, ret)),
        Ty::Named(name, args) if name == "CFunction" && args.len() == 1 => match &args[0] {
            Ty::Fn(params, ret) => Some((params, ret)),
            _ => None,
        },
        _ => None,
    }
}

fn unwrap_export_ref(mut item: &Item) -> &Item {
    while let Item::Export(inner) | Item::Public(inner) | Item::Private(inner) = item {
        item = inner;
    }
    item
}

fn unwrap_export(mut item: Item) -> Item {
    while let Item::Export(inner) | Item::Public(inner) | Item::Private(inner) = item {
        item = *inner;
    }
    item
}

fn coerce_numeric_literal(expr: &mut TypedExpr, expected: &Ty) {
    match &mut expr.kind {
        TypedExprKind::Null if expected.is_raw_ptr() => {
            expr.ty = expected.clone();
        }
        TypedExprKind::IntLit(value) => {
            if let Some(width) = expected.integer_width() {
                let fits = if expected.is_signed_integer() {
                    let min = -(1i128 << (width - 1));
                    let max = (1i128 << (width - 1)) - 1;
                    (min..=max).contains(value)
                } else {
                    *value >= 0 && *value <= (1i128 << width) - 1
                };
                if fits {
                    expr.ty = expected.clone();
                }
            }
        }
        TypedExprKind::FloatLit(_) if matches!(expected, Ty::Float32) => {
            expr.ty = Ty::Float32;
        }
        TypedExprKind::UnaryOp {
            op: crate::ast::UnaryOp::Neg,
            operand,
        } => {
            if let TypedExprKind::IntLit(value) = &operand.kind {
                if expected.is_signed_integer() {
                    let min = -(1i128 << (expected.integer_width().unwrap() - 1));
                    if value
                        .checked_neg()
                        .map_or(false, |negated| (min..=0).contains(&negated))
                    {
                        operand.ty = expected.clone();
                        expr.ty = expected.clone();
                    }
                }
            } else {
                coerce_numeric_literal(operand, expected);
                if operand.ty.compatible_with(expected) {
                    expr.ty = expected.clone();
                }
            }
        }
        TypedExprKind::BinOp { op, left, right }
            if matches!(
                op,
                crate::ast::BinOp::Add
                    | crate::ast::BinOp::Sub
                    | crate::ast::BinOp::Mul
                    | crate::ast::BinOp::Div
                    | crate::ast::BinOp::Rem
            ) && (expected.is_integer() || expected.is_float()) =>
        {
            coerce_numeric_literal(left, expected);
            coerce_numeric_literal(right, expected);
            if left.ty.compatible_with(expected) && right.ty.compatible_with(expected) {
                expr.ty = expected.clone();
            }
        }
        _ => {}
    }
}

fn builtin_trait_name(trait_name: &str) -> bool {
    matches!(trait_name, "Eq" | "Hash" | "Ord")
}

fn type_contains_generic(ty: &Ty, generic_names: &HashSet<String>) -> bool {
    match ty {
        Ty::Named(name, args) => {
            (args.is_empty() && generic_names.contains(name))
                || args
                    .iter()
                    .any(|arg| type_contains_generic(arg, generic_names))
        }
        Ty::List(inner)
        | Ty::Option(inner)
        | Ty::TaskHandle(inner)
        | Ty::Pointer(inner, _)
        | Ty::Reference(inner, _) => type_contains_generic(inner, generic_names),
        Ty::FixedArray(inner, _) => type_contains_generic(inner, generic_names),
        Ty::Result(ok, err) => {
            type_contains_generic(ok, generic_names) || type_contains_generic(err, generic_names)
        }
        Ty::Tuple(items) => items
            .iter()
            .any(|item| type_contains_generic(item, generic_names)),
        Ty::Fn(params, ret) => {
            params
                .iter()
                .any(|param| type_contains_generic(param, generic_names))
                || type_contains_generic(ret, generic_names)
        }
        _ => false,
    }
}

fn builtin_type_implements_trait(trait_name: &str, ty: &Ty) -> bool {
    match trait_name {
        "Eq" => matches!(
            ty,
            Ty::Int
                | Ty::Int8
                | Ty::Int16
                | Ty::Int32
                | Ty::UInt
                | Ty::UInt8
                | Ty::UInt16
                | Ty::UInt32
                | Ty::Bool
                | Ty::Char
                | Ty::String
                | Ty::Unit
        ),
        "Hash" => matches!(
            ty,
            Ty::Int
                | Ty::Int8
                | Ty::Int16
                | Ty::Int32
                | Ty::UInt
                | Ty::UInt8
                | Ty::UInt16
                | Ty::UInt32
                | Ty::Bool
                | Ty::Char
                | Ty::String
                | Ty::Unit
        ),
        "Ord" => matches!(
            ty,
            Ty::Int
                | Ty::Int8
                | Ty::Int16
                | Ty::Int32
                | Ty::UInt
                | Ty::UInt8
                | Ty::UInt16
                | Ty::UInt32
                | Ty::Bool
                | Ty::Char
                | Ty::String
                | Ty::Unit
        ),
        _ => false,
    }
}

impl<'s> TypeChecker<'s> {
    fn new(sink: &'s mut DiagnosticSink) -> Self {
        let mut tc = TypeChecker {
            sink,
            type_defs: HashMap::new(),
            type_aliases: HashMap::new(),
            trait_defs: HashMap::new(),
            trait_method_explicit_self: HashSet::new(),
            trait_impls: Vec::new(),
            trait_impl_methods: Vec::new(),
            current_self_ty: None,
            current_generic_params: Vec::new(),
            current_type_substitutions: HashMap::new(),
            fn_sigs: HashMap::new(),
            fn_generic_params: HashMap::new(),
            generic_function_decls: HashMap::new(),
            builtin_generic_functions: HashSet::new(),
            specialization_requests: Vec::new(),
            specialized_functions: HashMap::new(),
            next_specialization_id: 0,
            fn_effects: HashMap::new(),
            async_functions: HashSet::new(),
            current_effect: ast::FunctionEffect::Unspecified,
            await_allowed: false,
            current_async: false,
            task_group_depth: 0,
            spawn_target_span: None,
            const_types: HashMap::new(),
            static_types: HashMap::new(),
            mutable_statics: HashSet::new(),
            enum_variants: HashMap::new(),
            enum_variants_by_qualified: HashMap::new(),
            enum_payload_variants: HashMap::new(),
            enum_payload_variants_by_qualified: HashMap::new(),
            enum_payload_field_names_by_qualified: HashMap::new(),
            extern_functions: HashSet::new(),
            c_abi_functions: HashSet::new(),
            unsafe_depth: 0,
            lvalue_depth: 0,
            loop_depth: 0,
            ui_provider_enabled: false,
            ui_model_names: HashSet::new(),
            ui_surfaces: HashMap::new(),
            ui_copy_structs: HashSet::new(),
        };
        // Register built-in functions so calls to them type-check.
        tc.fn_sigs
            .insert("print".to_string(), (vec![Ty::String], Ty::Unit));
        tc.fn_sigs
            .insert("println".to_string(), (vec![Ty::String], Ty::Unit));
        tc.fn_sigs
            .insert("to_string".to_string(), (vec![Ty::String], Ty::String));
        tc.fn_sigs.insert(
            "to_int".to_string(),
            (vec![Ty::String], Ty::Option(Box::new(Ty::Int))),
        );
        tc.fn_sigs.insert(
            "to_float".to_string(),
            (vec![Ty::String], Ty::Option(Box::new(Ty::Float))),
        );
        tc.fn_sigs
            .insert("panic".to_string(), (vec![Ty::String], Ty::Unit));
        tc.fn_sigs
            .insert("assert".to_string(), (vec![Ty::Bool, Ty::String], Ty::Unit));
        // Phase 5/M4: cooperative blocking sleep (milliseconds).
        tc.fn_sigs
            .insert("sleep_builtin".to_string(), (vec![Ty::Int], Ty::Unit));
        tc.fn_sigs
            .insert("exit_builtin".to_string(), (vec![Ty::Int], Ty::Unit));
        tc.fn_sigs.insert(
            "args_builtin".to_string(),
            (vec![], Ty::List(Box::new(Ty::String))),
        );
        // Phase 6/M5 (ADR-024): cooperative task cancellation over the
        // same opaque `Int` handle `await` takes. Statement-shaped
        // (Unit) like `sleep_builtin` — the flag write is the whole
        // effect and the target's outcome arrives at its own `await` as
        // the pinned `task {id} cancelled` value. Idempotent by
        // contract; an unknown handle is a loud runtime failure, not a
        // soft `None` the caller could ignore.
        tc.fn_sigs
            .insert("task_cancel_builtin".to_string(), (vec![Ty::Int], Ty::Unit));
        // Phase 6/Wave 0 (ADR-020): monotonic millis since a
        // process-wide arbitrary epoch. Durations between reads are
        // the contract; wall-clock interpretation is a non-goal.
        tc.fn_sigs
            .insert("time_mono_ms_builtin".to_string(), (vec![], Ty::Int));
        // Wall-clock millis since the Unix epoch (1970-01-01T00:00:00Z).
        // NOT monotonic: NTP steps and manual clock changes can move it
        // backward. Durations belong on `time_mono_ms_builtin`; this one
        // exists for calendar/epoch math at the wrapper level.
        tc.fn_sigs
            .insert("time_unix_ms_builtin".to_string(), (vec![], Ty::Int));
        // Phase 6/Wave 0 (ADR-021): explicit-seed RNG. The builtin
        // pair threads an opaque handle (Int) — a plain Int keeps the
        // signature exact without inventing a value type the runtime
        // does not have yet (`Rng` in `.nv` is a struct wrapper).
        tc.fn_sigs
            .insert("rng_seed_builtin".to_string(), (vec![Ty::Int], Ty::Int));
        tc.fn_sigs
            .insert("rng_next_builtin".to_string(), (vec![Ty::Int], Ty::Int));
        let byte_buffer = || Ty::Named("ByteBuffer".to_string(), vec![]);
        for (name, args, result) in [
            ("byte_buffer_new_builtin", vec![Ty::Int], byte_buffer()),
            (
                "byte_buffer_clone_builtin",
                vec![byte_buffer()],
                byte_buffer(),
            ),
            ("byte_buffer_len_builtin", vec![byte_buffer()], Ty::Int),
            ("byte_buffer_capacity_builtin", vec![byte_buffer()], Ty::Int),
            (
                "byte_buffer_append_builtin",
                vec![byte_buffer(), Ty::Int],
                Ty::Int,
            ),
            (
                "byte_buffer_get_builtin",
                vec![byte_buffer(), Ty::Int],
                Ty::Int,
            ),
            (
                "byte_buffer_set_builtin",
                vec![byte_buffer(), Ty::Int, Ty::Int],
                Ty::Int,
            ),
            (
                "byte_buffer_align_builtin",
                vec![byte_buffer(), Ty::Int],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
            ),
            (
                "byte_buffer_snapshot_builtin",
                vec![byte_buffer()],
                Ty::List(Box::new(Ty::Int)),
            ),
            ("byte_buffer_release_builtin", vec![byte_buffer()], Ty::Int),
        ] {
            tc.fn_sigs.insert(name.to_string(), (args, result));
        }
        let byte_buffer_view = || Ty::Named("ByteBufferView".to_string(), vec![]);
        for (name, args, result) in [
            (
                "byte_buffer_slice_builtin",
                vec![byte_buffer(), Ty::Int, Ty::Int],
                Ty::Result(Box::new(byte_buffer_view()), Box::new(Ty::String)),
            ),
            (
                "byte_buffer_view_len_builtin",
                vec![byte_buffer_view()],
                Ty::Int,
            ),
            (
                "byte_buffer_view_get_builtin",
                vec![byte_buffer_view(), Ty::Int],
                Ty::Int,
            ),
            (
                "byte_buffer_view_release_builtin",
                vec![byte_buffer_view()],
                Ty::Int,
            ),
        ] {
            tc.fn_sigs.insert(name.to_string(), (args, result));
        }
        for (suffix, value_ty) in [
            ("u8", Ty::UInt8),
            ("i8", Ty::Int8),
            ("u16", Ty::UInt16),
            ("i16", Ty::Int16),
            ("u32", Ty::UInt32),
            ("i32", Ty::Int32),
            ("u64", Ty::UInt),
            ("i64", Ty::Int),
        ] {
            let endians: &[&str] = if suffix.ends_with('8') {
                &[""]
            } else {
                &["_le", "_be"]
            };
            for endian in endians {
                let write_name = format!("byte_buffer_write_{suffix}{endian}_builtin");
                tc.fn_sigs.insert(
                    write_name,
                    (
                        vec![byte_buffer(), value_ty.clone()],
                        Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
                    ),
                );
                let patch_name = format!("byte_buffer_patch_{suffix}{endian}_builtin");
                tc.fn_sigs.insert(
                    patch_name,
                    (
                        vec![byte_buffer(), Ty::Int, value_ty.clone()],
                        Ty::Result(Box::new(value_ty.clone()), Box::new(Ty::String)),
                    ),
                );
            }
        }
        let key = Ty::Named("K".to_string(), Vec::new());
        let value = Ty::Named("V".to_string(), Vec::new());
        let ordered_map = Ty::Named("OrderedMap".to_string(), vec![key.clone(), value.clone()]);
        let ordered_set = Ty::Named("OrderedSet".to_string(), vec![key.clone()]);
        let ord_key = ast::GenericParam {
            name: "K".to_string(),
            bounds: vec!["Ord".to_string()],
            span: Span { start: 0, end: 0 },
        };
        let value_param = ast::GenericParam {
            name: "V".to_string(),
            bounds: Vec::new(),
            span: Span { start: 0, end: 0 },
        };
        for (name, params, result, generic_params) in [
            (
                "ordered_map_new_builtin",
                vec![],
                ordered_map.clone(),
                vec![ord_key.clone(), value_param.clone()],
            ),
            (
                "ordered_map_len_builtin",
                vec![ordered_map.clone()],
                Ty::Int,
                vec![ord_key.clone(), value_param.clone()],
            ),
            (
                "ordered_map_insert_builtin",
                vec![ordered_map.clone(), key.clone(), value.clone()],
                Ty::Bool,
                vec![ord_key.clone(), value_param.clone()],
            ),
            (
                "ordered_map_contains_builtin",
                vec![ordered_map.clone(), key.clone()],
                Ty::Bool,
                vec![ord_key.clone(), value_param.clone()],
            ),
            (
                "ordered_map_get_or_builtin",
                vec![ordered_map.clone(), key.clone(), value.clone()],
                value.clone(),
                vec![ord_key.clone(), value_param.clone()],
            ),
            (
                "ordered_map_remove_builtin",
                vec![ordered_map.clone(), key.clone()],
                Ty::Bool,
                vec![ord_key.clone(), value_param.clone()],
            ),
            (
                "ordered_map_key_at_builtin",
                vec![ordered_map.clone(), Ty::Int],
                key.clone(),
                vec![ord_key.clone(), value_param.clone()],
            ),
            (
                "ordered_map_value_at_builtin",
                vec![ordered_map.clone(), Ty::Int],
                value.clone(),
                vec![ord_key.clone(), value_param.clone()],
            ),
            (
                "ordered_map_release_builtin",
                vec![ordered_map],
                Ty::Int,
                vec![ord_key.clone(), value_param.clone()],
            ),
            (
                "ordered_set_new_builtin",
                vec![],
                ordered_set.clone(),
                vec![ord_key.clone()],
            ),
            (
                "ordered_set_len_builtin",
                vec![ordered_set.clone()],
                Ty::Int,
                vec![ord_key.clone()],
            ),
            (
                "ordered_set_insert_builtin",
                vec![ordered_set.clone(), key.clone()],
                Ty::Bool,
                vec![ord_key.clone()],
            ),
            (
                "ordered_set_contains_builtin",
                vec![ordered_set.clone(), key.clone()],
                Ty::Bool,
                vec![ord_key.clone()],
            ),
            (
                "ordered_set_remove_builtin",
                vec![ordered_set.clone(), key.clone()],
                Ty::Bool,
                vec![ord_key.clone()],
            ),
            (
                "ordered_set_at_builtin",
                vec![ordered_set.clone(), Ty::Int],
                key,
                vec![ord_key.clone()],
            ),
            (
                "ordered_set_release_builtin",
                vec![ordered_set],
                Ty::Int,
                vec![ord_key],
            ),
        ] {
            tc.fn_sigs.insert(name.to_string(), (params, result));
            tc.fn_generic_params
                .insert(name.to_string(), generic_params);
            tc.builtin_generic_functions.insert(name.to_string());
        }
        // Phase 5/M4 (ADR-018): list growth for derived decoding.
        // `Unknown` is compatible with every element type, so one
        // signature serves all `T` without generics.
        tc.fn_sigs.insert(
            "list_append_builtin".to_string(),
            (
                vec![Ty::List(Box::new(Ty::Unknown)), Ty::Unknown],
                Ty::List(Box::new(Ty::Unknown)),
            ),
        );
        let byte_ptr = || Ty::Named("Ptr".to_string(), vec![Ty::UInt8]);
        tc.fn_sigs.insert(
            "alloc_bytes_builtin".to_string(),
            (vec![Ty::Int], byte_ptr()),
        );
        tc.fn_sigs.insert(
            "realloc_bytes_builtin".to_string(),
            (vec![byte_ptr(), Ty::Int], byte_ptr()),
        );
        tc.fn_sigs.insert(
            "free_bytes_builtin".to_string(),
            (vec![byte_ptr()], Ty::Unit),
        );
        // Phase 6.5 / UI-S0 (managed mode, ARC): the managed-heap
        // builtins. The heap value types are *named* types rather than
        // new `Ty` variants: `Arc<T>` is `Ty::Named("Arc", [T])`, which
        // is exactly what a user annotation already lowers to, so the
        // type system needs no new case for them.
        //
        // The type ARGUMENT is `Unknown`, which is what makes these
        // signatures precise where it matters and lenient only where
        // they must be. `Unknown` is compatible with everything, so
        // `Arc<Int>` satisfies an expected `Arc<Unknown>`; but the
        // wrapper NAME is still compared, so passing a `Weak` where an
        // `Arc` is expected is a compile-time `E0200` rather than a
        // runtime panic. That is the whole point of typing these at
        // all: without it the builtin table cannot tell a refcount
        // bump from a weak upgrade.
        //
        // Only `Arc<T>` is annotatable in source. `Weak` and `Unowned`
        // are reserved lexer keywords (token.rs) that the parser never
        // consumes, so `Weak<T>` in a type position does not parse;
        // programs obtain those types from inference
        // (`let w = weak_create_builtin(a)`) and never need to spell
        // them. Recorded as a limitation rather than worked around by
        // unreserving keywords.
        let arc = || Ty::Named("Arc".to_string(), vec![Ty::Unknown]);
        let weak = || Ty::Named("Weak".to_string(), vec![Ty::Unknown]);
        let unowned = || Ty::Named("Unowned".to_string(), vec![Ty::Unknown]);
        // `T -> Arc<T>`: the value is moved onto the managed heap.
        tc.fn_sigs
            .insert("heap_alloc_builtin".to_string(), (vec![Ty::Unknown], arc()));
        // `Arc<T> -> Arc<T>`: a new strong reference to the same object.
        tc.fn_sigs
            .insert("arc_retain_builtin".to_string(), (vec![arc()], arc()));
        // `Arc<T> -> ()`: drop one strong reference. Statement-shaped.
        tc.fn_sigs
            .insert("arc_release_builtin".to_string(), (vec![arc()], Ty::Unit));
        // `Arc<T> -> T`: read through a strong reference. The primitive
        // that makes an `Arc` usable at all — without it a strong
        // reference is opaque (retainable, releasable, unreadable), so no
        // structure can be built on the managed heap.
        tc.fn_sigs
            .insert("arc_load_builtin".to_string(), (vec![arc()], Ty::Unknown));
        // `Arc<T> -> Int`: heap identity. The primitive that makes an
        // identity-based diff possible — and deliberately the ONLY new
        // surface here, because identity is all a diff needs.
        tc.fn_sigs
            .insert("arc_id_builtin".to_string(), (vec![arc()], Ty::Int));
        // `([Arc<T>], [Arc<T>]) -> [Int]`: the positions whose heap
        // identities differ, in one pass. The basis of the O(N)
        // re-render walk; interpreter-only for now (VM/native refuse
        // managed builtins they do not mirror, loudly).
        tc.fn_sigs.insert(
            "arc_identity_diff_builtin".to_string(),
            (
                vec![Ty::List(Box::new(arc())), Ty::List(Box::new(arc()))],
                Ty::List(Box::new(Ty::Int)),
            ),
        );
        // `Arc<T> -> Weak<T>`: a non-owning observer that does not keep
        // the object alive.
        tc.fn_sigs
            .insert("weak_create_builtin".to_string(), (vec![arc()], weak()));
        // `Weak<T> -> Option<Arc<T>>`: upgrade, or `None` once the last
        // strong reference is gone. `Option` rather than a panic,
        // because "already dead" is a normal state for a weak ref.
        tc.fn_sigs.insert(
            "weak_load_builtin".to_string(),
            (vec![weak()], Ty::Option(Box::new(arc()))),
        );
        // `Arc<T> -> Unowned<T>`: a checked back-reference that does not
        // affect the count. Traps on use-after-free (see
        // `unowned_load_builtin`), which is the deliberate difference
        // from `weak`.
        tc.fn_sigs.insert(
            "unowned_create_builtin".to_string(),
            (vec![arc()], unowned()),
        );
        // `Unowned<T> -> T`: dereference, trapping if the object is gone.
        tc.fn_sigs.insert(
            "unowned_load_builtin".to_string(),
            (vec![unowned()], Ty::Unknown),
        );
        tc.fn_sigs
            .insert("run".to_string(), (vec![Ty::Unknown], Ty::Unit));
        tc.fn_sigs
            .insert("load_data".to_string(), (vec![], Ty::Unit));
        tc.fn_sigs.insert(
            "fs_read_text".to_string(),
            (
                vec![Ty::String],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "fs_write_text".to_string(),
            (
                vec![Ty::String, Ty::String],
                Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "fs_read_bytes".to_string(),
            (
                vec![Ty::String],
                Ty::Result(Box::new(Ty::List(Box::new(Ty::Int))), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "fs_write_bytes".to_string(),
            (
                vec![Ty::String, Ty::List(Box::new(Ty::Int))],
                Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs
            .insert("fs_exists".to_string(), (vec![Ty::String], Ty::Bool));
        tc.fn_sigs.insert(
            "fs_list_dir_builtin".to_string(),
            (
                vec![Ty::String],
                Ty::Result(
                    Box::new(Ty::List(Box::new(Ty::Named(
                        "DirEntry".to_string(),
                        Vec::new(),
                    )))),
                    Box::new(Ty::String),
                ),
            ),
        );
        tc.fn_sigs
            .insert("io_write".to_string(), (vec![Ty::String], Ty::Unit));
        tc.fn_sigs
            .insert("io_writeln".to_string(), (vec![Ty::String], Ty::Unit));
        tc.fn_sigs.insert(
            "env_get_builtin".to_string(),
            (vec![Ty::String], Ty::Option(Box::new(Ty::String))),
        );
        tc.fn_sigs.insert(
            "config_get_builtin".to_string(),
            (
                vec![Ty::String, Ty::String],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "json_validate_builtin".to_string(),
            (
                vec![Ty::String],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "json_get_string_builtin".to_string(),
            (
                vec![Ty::String, Ty::String],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "json_quote_builtin".to_string(),
            (vec![Ty::String], Ty::String),
        );
        tc.fn_sigs.insert(
            "json_object_string_pair_builtin".to_string(),
            (
                vec![Ty::String, Ty::String, Ty::String, Ty::String],
                Ty::String,
            ),
        );
        tc.fn_sigs.insert(
            "process_run_builtin".to_string(),
            (
                vec![Ty::String, Ty::List(Box::new(Ty::String))],
                Ty::Result(
                    Box::new(Ty::Named("ProcessOutput".to_string(), Vec::new())),
                    Box::new(Ty::String),
                ),
            ),
        );
        tc.fn_sigs.insert(
            "fs_modified_millis_builtin".to_string(),
            (
                vec![Ty::String],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "http_send_builtin".to_string(),
            (
                vec![
                    Ty::String,
                    Ty::String,
                    // Header pairs are lists-of-2-lists (`[[String]]`):
                    // tuple VALUES are unimplemented (the parser keeps
                    // only the first element), so the `.nv` surface
                    // spells pairs as 2-lists, matching what the
                    // builtin matches on at runtime.
                    Ty::List(Box::new(Ty::List(Box::new(Ty::String)))),
                    Ty::String,
                ],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "otel_export_span_builtin".to_string(),
            (
                vec![Ty::String, Ty::String, Ty::Int, Ty::Int, Ty::String],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "http_server_listen".to_string(),
            (
                vec![Ty::Int],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "http_server_register_route".to_string(),
            (vec![Ty::Int, Ty::String, Ty::String, Ty::String], Ty::Unit),
        );
        tc.fn_sigs.insert(
            "http_server_serve_loop".to_string(),
            (vec![Ty::Int], Ty::Unit),
        );
        tc.fn_sigs.insert(
            "http_server_shutdown".to_string(),
            (vec![Ty::Int], Ty::Unit),
        );
        tc.fn_sigs.insert(
            "env_set_builtin".to_string(),
            (vec![Ty::String, Ty::String], Ty::Unit),
        );
        tc.fn_sigs.insert(
            "dotenv_load_builtin".to_string(),
            (
                vec![Ty::String],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "log_emit_builtin".to_string(),
            (vec![Ty::String, Ty::String], Ty::Unit),
        );
        tc.fn_sigs.insert(
            "db_open_builtin".to_string(),
            (
                vec![Ty::String],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "db_exec_builtin".to_string(),
            (
                vec![Ty::Int, Ty::String, Ty::String],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "db_query_builtin".to_string(),
            (
                vec![Ty::Int, Ty::String, Ty::String],
                Ty::Result(
                    Box::new(Ty::List(Box::new(Ty::String))),
                    Box::new(Ty::String),
                ),
            ),
        );
        tc.fn_sigs.insert(
            "db_close_builtin".to_string(),
            (
                vec![Ty::Int],
                Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "doc_parse_builtin".to_string(),
            (
                vec![Ty::String],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "doc_free_builtin".to_string(),
            (
                vec![Ty::Int],
                Ty::Result(Box::new(Ty::Unit), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "doc_get_string_builtin".to_string(),
            (
                vec![Ty::Int, Ty::String],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "doc_get_int_builtin".to_string(),
            (
                vec![Ty::Int, Ty::String],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "doc_get_float_builtin".to_string(),
            (
                vec![Ty::Int, Ty::String],
                Ty::Result(Box::new(Ty::Float), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "doc_get_bool_builtin".to_string(),
            (
                vec![Ty::Int, Ty::String],
                Ty::Result(Box::new(Ty::Bool), Box::new(Ty::String)),
            ),
        );
        // Phase 5/M4 (ADR-018): char field decode + array element
        // text for derived `List<T>` decoding.
        tc.fn_sigs.insert(
            "doc_get_char_builtin".to_string(),
            (
                vec![Ty::Int, Ty::String],
                Ty::Result(Box::new(Ty::Char), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "doc_get_index_builtin".to_string(),
            (
                vec![Ty::Int, Ty::Int],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "doc_has_builtin".to_string(),
            (vec![Ty::Int, Ty::String], Ty::Bool),
        );
        tc.fn_sigs.insert(
            "doc_get_doc_builtin".to_string(),
            (
                vec![Ty::Int, Ty::String],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "doc_len_builtin".to_string(),
            (
                vec![Ty::Int],
                Ty::Result(Box::new(Ty::Int), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "doc_stringify_builtin".to_string(),
            (
                vec![Ty::Int],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
            ),
        );
        tc.fn_sigs.insert(
            "json_serialize_builtin".to_string(),
            (
                vec![Ty::Unknown],
                Ty::Result(Box::new(Ty::String), Box::new(Ty::String)),
            ),
        );
        for (name, (params, _)) in &mut tc.fn_sigs {
            if crate::hir::types::builtin_requires_world(name) {
                params.insert(0, Ty::Named("World".to_string(), Vec::new()));
            }
        }
        for name in tc.fn_sigs.keys() {
            let effect = if is_pure_builtin(name) {
                ast::FunctionEffect::Pure
            } else {
                ast::FunctionEffect::Effectful
            };
            tc.fn_effects.insert(name.clone(), effect);
        }
        tc
    }

    // ── Program ───────────────────────────────────────────────────────────────

    fn check_program(&mut self, program: Program) -> Module {
        self.ui_provider_enabled = program
            .imports
            .iter()
            .any(|import| import.path.len() == 1 && import.path[0] == "@ui");
        let mut native_link_libraries = Vec::new();
        for item in &program.items {
            let (role, span) = match unwrap_export_ref(item) {
                Item::UiModel(model) => ("model", &model.span),
                Item::UiPulse(pulse) => ("pulse", &pulse.span),
                Item::UiSurface(surface) => ("surface", &surface.span),
                Item::UiBind(binding) => ("bind", &binding.span),
                _ => continue,
            };
            if !self.ui_provider_enabled {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "UI `{role}` declarations require `import @ui` in this file"
                    ))
                    .with_span(span.clone(), "UI provider not imported")
                    .with_code("E0211"),
                );
                continue;
            }
            if role != "bind" {
                continue;
            }
            self.sink.emit(
                Diagnostic::error("UI `bind` declarations have no executable render host yet")
                    .with_span(span.clone(), "requires a connected UI runtime and renderer")
                    .with_code("E0210"),
            );
        }
        for item in &program.items {
            if let Item::Alias(alias) = unwrap_export_ref(item) {
                if alias.name == "World" {
                    self.sink.emit(
                        Diagnostic::error("`World` is a reserved capability type")
                            .with_span(alias.span.clone(), "cannot redefine `World`")
                            .with_code("E0208"),
                    );
                    continue;
                }
                if self.type_aliases.contains_key(&alias.name) {
                    self.sink.emit(
                        Diagnostic::error(format!("duplicate type alias `{}`", alias.name))
                            .with_span(alias.span.clone(), "duplicate alias")
                            .with_code("E0208"),
                    );
                } else {
                    self.type_aliases.insert(alias.name.clone(), alias.clone());
                }
            }
        }
        self.validate_type_aliases();

        for item in &program.items {
            if let Item::Function(function) = unwrap_export_ref(item) {
                if let Some(library) = &function.link_name {
                    if !native_link_libraries.contains(library) {
                        native_link_libraries.push(library.clone());
                    }
                }
            }
        }

        // Pass 1: collect all type definitions so forward references work.
        let mut structs: Vec<Struct> = Vec::new();
        let mut enums: Vec<Enum> = Vec::new();
        let mut traits: Vec<Trait> = Vec::new();
        let mut constants: Vec<Const> = Vec::new();
        let mut constant_dependencies = Vec::new();
        let mut constant_spans = Vec::new();
        let mut statics: Vec<Static> = Vec::new();
        let mut ui_models = Vec::new();

        for item in &program.items {
            if let Item::Const(c) = unwrap_export_ref(item) {
                if let Some(annotation) = &c.ty {
                    let ty = self.lower_ty(annotation);
                    self.const_types.insert(c.name.clone(), ty);
                }
            }
        }

        for item in &program.items {
            if let Item::Static(s) = unwrap_export_ref(item) {
                let ty = self.lower_ty(&s.ty);
                self.static_types.insert(s.name.clone(), ty);
                if s.mutable {
                    self.mutable_statics.insert(s.name.clone());
                }
            }
        }

        for item in &program.items {
            match unwrap_export_ref(item) {
                Item::Struct(s) => {
                    if s.name == "World" {
                        self.sink.emit(
                            Diagnostic::error("`World` is a reserved capability type")
                                .with_span(s.span.clone(), "cannot define `World` as a struct")
                                .with_code("E0208"),
                        );
                        continue;
                    }
                    let hir_struct = self.lower_struct(s);
                    if s.repr_c {
                        for (source_field, (field_name, field_ty)) in
                            s.fields.iter().zip(&hir_struct.fields)
                        {
                            if !is_export_c_abi_type(field_ty, false) {
                                self.sink.emit(
                                    Diagnostic::error(format!(
                                        "field `{field_name}` of `#[repr(C)]` struct `{}` has unsupported C layout type `{field_ty}`; use fixed-width scalars, `Ptr<T>`, or an explicit C function pointer",
                                        hir_struct.name
                                    ))
                                    .with_span(source_field.ty.span(), "unsupported C field type")
                                    .with_code("E0207"),
                                );
                            }
                        }
                    }
                    self.type_defs.insert(
                        hir_struct.name.clone(),
                        TypeDef::Struct(hir_struct.fields.clone()),
                    );
                    structs.push(hir_struct);
                }
                Item::Enum(e) => {
                    if e.name == "World" {
                        self.sink.emit(
                            Diagnostic::error("`World` is a reserved capability type")
                                .with_span(e.span.clone(), "cannot define `World` as an enum")
                                .with_code("E0208"),
                        );
                        continue;
                    }
                    let hir_enum = self.lower_enum(e);
                    self.type_defs.insert(
                        hir_enum.name.clone(),
                        TypeDef::Enum(hir_enum.variants.clone()),
                    );
                    // Register enum variant constructors
                    for ((variant_name, payload_tys), source_variant) in
                        hir_enum.variants.iter().zip(&e.variants)
                    {
                        if !payload_tys.is_empty() {
                            // For payload variants, the constructor is a function from payload to enum
                            let constructor_ty = Ty::Named(hir_enum.name.clone(), vec![]);
                            self.fn_sigs.insert(
                                variant_name.clone(),
                                (payload_tys.clone(), constructor_ty),
                            );
                            self.enum_payload_variants.insert(
                                variant_name.clone(),
                                (hir_enum.name.clone(), payload_tys.clone()),
                            );
                            self.enum_payload_variants_by_qualified.insert(
                                (hir_enum.name.clone(), variant_name.clone()),
                                payload_tys.clone(),
                            );
                            self.enum_payload_field_names_by_qualified.insert(
                                (hir_enum.name.clone(), variant_name.clone()),
                                source_variant.field_names.clone(),
                            );
                        } else {
                            // For payload-less variants, register in enum_variants map
                            self.enum_variants.insert(
                                variant_name.clone(),
                                (hir_enum.name.clone(), payload_tys.clone()),
                            );
                            self.enum_variants_by_qualified.insert(
                                (hir_enum.name.clone(), variant_name.clone()),
                                payload_tys.clone(),
                            );
                        }
                    }
                    enums.push(hir_enum);
                }
                Item::Trait(t) => {
                    let hir_trait = self.lower_trait(t);
                    for method in &t.members {
                        if method
                            .params
                            .first()
                            .is_some_and(|parameter| parameter.name == "self")
                        {
                            self.trait_method_explicit_self
                                .insert((t.name.clone(), method.name.clone()));
                        }
                    }
                    self.trait_defs
                        .insert(hir_trait.name.clone(), hir_trait.methods.clone());
                    traits.push(hir_trait);
                }
                Item::Const(c) => {
                    let declared_ty = c.ty.as_ref().map(|ty| self.lower_ty(ty));
                    let mut env = LocalEnv::new(&[], &Ty::Unit);
                    let mut value = self.infer_expr(&c.value, &mut env);
                    let ty = declared_ty.unwrap_or_else(|| value.ty.clone());
                    if ty.is_unknown() || ty.is_error() {
                        self.sink.emit(
                            Diagnostic::error(format!(
                                "cannot infer the type of constant `{}`",
                                c.name
                            ))
                            .with_span(c.span.clone(), "add a type annotation")
                            .with_code("E0208"),
                        );
                    }
                    coerce_numeric_literal(&mut value, &ty);
                    if !value.ty.compatible_with(&ty) {
                        self.emit_mismatch(&ty, &value.ty, &c.value.span(), "constant initializer");
                    }
                    self.const_types.insert(c.name.clone(), ty.clone());
                    let const_names = self.const_types.keys().cloned().collect();
                    let unit_variants = self.enum_variants.keys().cloned().collect();
                    let payload_variants = self.enum_payload_variants.keys().cloned().collect();
                    let dependencies = collect_const_dependencies(
                        &c.value,
                        &const_names,
                        &unit_variants,
                        &payload_variants,
                    );
                    if dependencies.is_none() {
                        self.sink.emit(
                            Diagnostic::error(
                                "constant initializer must use only literals, constants, and constant constructors",
                            )
                            .with_span(c.value.span(), "not a constant expression")
                            .with_code("E0200"),
                        );
                    }
                    constant_dependencies.push(dependencies.unwrap_or_default());
                    constant_spans.push(c.span.clone());
                    constants.push(Const {
                        name: c.name.clone(),
                        ty,
                        value,
                    });
                }
                Item::Static(s) => {
                    let ty = self.lower_ty(&s.ty);
                    let mut env = LocalEnv::new(&[], &Ty::Unit);
                    let mut value = self.infer_expr(&s.value, &mut env);
                    coerce_numeric_literal(&mut value, &ty);
                    if !value.ty.compatible_with(&ty) {
                        self.emit_mismatch(&ty, &value.ty, &s.span, "static initializer");
                    }
                    statics.push(Static {
                        name: s.name.clone(),
                        ty,
                        value,
                        mutable: s.mutable,
                    });
                }
                Item::Mod(_) => {
                    // For M0, modules are passed through without type-checking their contents.
                    // A full implementation would recursively type-check nested items.
                }
                _ => {}
            }
        }

        if self.ui_provider_enabled {
            self.type_defs.entry("Choice".into()).or_insert_with(|| {
                TypeDef::Struct(vec![
                    ("id".into(), Ty::String),
                    ("label".into(), Ty::String),
                ])
            });
            self.type_defs
                .insert("TapEvent".into(), TypeDef::Struct(Vec::new()));
            self.type_defs.insert(
                "SubmitEvent".into(),
                TypeDef::Struct(vec![("value".into(), Ty::String)]),
            );
            self.type_defs.insert(
                "FocusEvent".into(),
                TypeDef::Struct(vec![("focused".into(), Ty::Bool)]),
            );
            self.type_defs.insert(
                "PointerEvent".into(),
                TypeDef::Struct(vec![("x".into(), Ty::Float), ("y".into(), Ty::Float)]),
            );
        }

        for item in &program.items {
            let Item::UiModel(model) = unwrap_export_ref(item) else {
                continue;
            };
            let mut env = LocalEnv::new(&[], &Ty::Unit);
            let mut fields = Vec::new();
            let mut typed_fields = Vec::new();
            let mut field_names = HashSet::new();
            for stmt in &model.body.stmts {
                let (name, ty, span, initial_value) = match stmt {
                    Stmt::UiField(field) => {
                        let expected = self.lower_ty(&field.ty);
                        let mut value = self.infer_expr(&field.value, &mut env);
                        coerce_numeric_literal(&mut value, &expected);
                        if !value.ty.compatible_with(&expected) {
                            self.emit_mismatch(
                                &expected,
                                &value.ty,
                                &field.span,
                                "UI model field initializer",
                            );
                        }
                        (field.name.clone(), expected, field.span.clone(), value)
                    }
                    Stmt::Decl(field) => {
                        let value = self.infer_expr(&field.value, &mut env);
                        (
                            field.name.clone(),
                            value.ty.clone(),
                            field.span.clone(),
                            value,
                        )
                    }
                    _ => {
                        self.sink.emit(
                            Diagnostic::error(
                                "UI model bodies may contain only field declarations",
                            )
                            .with_span(model.span.clone(), "not a model field")
                            .with_code("E0200"),
                        );
                        continue;
                    }
                };
                if !field_names.insert(name.clone()) {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "UI model `{}` declares field `{name}` more than once",
                            model.name
                        ))
                        .with_span(span, "duplicate model field")
                        .with_code("E0200"),
                    );
                    continue;
                }
                env.bind(name.clone(), ty.clone());
                fields.push((name.clone(), ty.clone()));
                typed_fields.push(hir::items::UiModelField {
                    name,
                    ty,
                    initial_value,
                    span,
                });
            }
            structs.push(Struct {
                name: model.name.clone(),
                fields: fields.clone(),
                repr_c: false,
            });
            self.type_defs
                .insert(model.name.clone(), TypeDef::Struct(fields));
            self.ui_model_names.insert(model.name.clone());
            ui_models.push(hir::items::UiModel {
                name: model.name.clone(),
                fields: typed_fields,
                span: model.span.clone(),
            });
        }

        loop {
            let copyable = self
                .type_defs
                .iter()
                .filter_map(|(name, definition)| match definition {
                    TypeDef::Struct(fields)
                        if fields
                            .iter()
                            .all(|(_, ty)| ui_copy_eligible(ty, &self.ui_copy_structs)) =>
                    {
                        Some(name.clone())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>();
            let previous_len = self.ui_copy_structs.len();
            self.ui_copy_structs.extend(copyable);
            if self.ui_copy_structs.len() == previous_len {
                break;
            }
        }

        if self.ui_provider_enabled {
            for item in &program.items {
                if let Item::UiSurface(surface) = unwrap_export_ref(item) {
                    let params = surface
                        .params
                        .iter()
                        .map(|param| (param.name.clone(), self.lower_ty(&param.ty)))
                        .collect();
                    self.ui_surfaces
                        .insert(surface.name.clone(), UiSurfaceSignature { params });
                }
            }
        }

        let (constants, constant_cycle) = order_constants(constants, constant_dependencies);
        if let Some(index) = constant_cycle {
            self.sink.emit(
                Diagnostic::error("constant initializers contain a dependency cycle")
                    .with_span(constant_spans[index].clone(), "constant in this cycle")
                    .with_code("E0200"),
            );
        }

        // Pass 1b: verify impl blocks against traits
        for item in &program.items {
            if let Item::Impl(impl_block) = unwrap_export_ref(item) {
                self.verify_impl_block(impl_block);
            }
        }

        // Pass 2: collect all function signatures (needed for callee resolution).
        for item in &program.items {
            match unwrap_export_ref(item) {
                Item::Function(f) | Item::UiPulse(f) => {
                    let params: Vec<Ty> = f.params.iter().map(|p| self.lower_ty(&p.ty)).collect();
                    let ret = match &f.return_ty {
                        Some(t) => self.lower_ty(t),
                        None => Ty::Unit,
                    };
                    self.fn_sigs.insert(f.name.clone(), (params, ret));
                    if !f.generic_params.is_empty() {
                        self.fn_generic_params
                            .insert(f.name.clone(), f.generic_params.clone());
                        self.generic_function_decls
                            .insert(f.name.clone(), f.clone());
                    }
                    self.fn_effects.insert(f.name.clone(), f.effect);
                    if f.is_async {
                        self.async_functions.insert(f.name.clone());
                    }
                    if f.extern_abi.is_some() {
                        self.extern_functions.insert(f.name.clone());
                    }
                    if f.extern_abi.is_some() || f.is_c_abi_export {
                        self.c_abi_functions.insert(f.name.clone());
                    }
                }
                Item::BareDecl(decl) if decl.name == "_ffi" => {
                    for stmt in &decl.body.stmts {
                        if let ast::Stmt::Function(function) = stmt {
                            let params = function
                                .params
                                .iter()
                                .map(|p| self.lower_ty(&p.ty))
                                .collect();
                            let ret = function
                                .return_ty
                                .as_ref()
                                .map(|ty| self.lower_ty(ty))
                                .unwrap_or(Ty::Unit);
                            self.fn_sigs.insert(function.name.clone(), (params, ret));
                            if !function.generic_params.is_empty() {
                                self.fn_generic_params
                                    .insert(function.name.clone(), function.generic_params.clone());
                            }
                            self.fn_effects
                                .insert(function.name.clone(), function.effect);
                            if function.is_async {
                                self.async_functions.insert(function.name.clone());
                            }
                            if function.extern_abi.is_some() {
                                self.extern_functions.insert(function.name.clone());
                            }
                            if function.extern_abi.is_some() || function.is_c_abi_export {
                                self.c_abi_functions.insert(function.name.clone());
                            }
                        }
                    }
                }
                Item::Task(t) => {
                    // Task declarations register an opaque join-handle
                    // signature (Phase 5/M4): calls yield `Int`.
                    let params: Vec<Ty> = t.params.iter().map(|p| self.lower_ty(&p.ty)).collect();
                    self.fn_sigs.insert(t.name.clone(), (params, Ty::Int));
                    self.fn_effects
                        .insert(t.name.clone(), ast::FunctionEffect::Effectful);
                }
                Item::BareDecl(decl) if decl.name == "main" => {
                    // Special case: treat `main` as a function even if classified as component.
                    let params: Vec<Ty> = decl
                        .params
                        .clone()
                        .unwrap_or_default()
                        .iter()
                        .map(|p| self.lower_ty(&p.ty))
                        .collect();
                    let ret = match &decl.return_ty {
                        Some(t) => self.lower_ty(t),
                        None => Ty::Unit,
                    };
                    self.fn_sigs.insert(decl.name.clone(), (params, ret));
                    self.fn_effects
                        .insert(decl.name.clone(), ast::FunctionEffect::Unspecified);
                }
                // Other BareDecls (components) — skip.
                _ => {}
            }
        }
        let (ui_surfaces, ui_binds) = self.check_ui_surfaces(&program.items);

        let mut methods_for_inference = Vec::new();
        for item in &program.items {
            let Item::Impl(impl_block) = unwrap_export_ref(item) else {
                continue;
            };
            let Some(TypeExpr::Named(trait_name, _, _)) = &impl_block.for_trait else {
                continue;
            };
            let Some(trait_methods) = self.trait_defs.get(trait_name) else {
                continue;
            };
            methods_for_inference.extend(
                impl_block
                    .methods
                    .iter()
                    .filter(|method| trait_methods.iter().any(|(name, _)| name == &method.name))
                    .cloned(),
            );
        }
        let enum_variant_names = self
            .enum_variants
            .keys()
            .chain(self.enum_payload_variants.keys())
            .cloned()
            .collect();
        let inferred_method_effects = infer_method_effects(
            &methods_for_inference,
            &self.fn_effects,
            &enum_variant_names,
            &self.mutable_statics,
        );

        let mut trait_impl_functions = Vec::new();
        let mut method_index = 0usize;
        let mut inferred_method_index = 0usize;
        for item in &program.items {
            let Item::Impl(impl_block) = unwrap_export_ref(item) else {
                continue;
            };
            let Some(TypeExpr::Named(trait_name, _, _)) = &impl_block.for_trait else {
                continue;
            };
            let Some(trait_methods) = self.trait_defs.get(trait_name).cloned() else {
                continue;
            };
            let receiver_ty = self.lower_ty(&impl_block.ty);
            let old_self_ty = self.current_self_ty.replace(receiver_ty.clone());
            for method in &impl_block.methods {
                let Some((_, (trait_params, trait_return_ty))) =
                    trait_methods.iter().find(|(name, _)| name == &method.name)
                else {
                    continue;
                };
                let method_effect = inferred_method_effects[inferred_method_index];
                inferred_method_index += 1;
                let function_name = loop {
                    let candidate = format!("__noct_trait_method_{method_index}_{}", method.name);
                    method_index += 1;
                    if !self.fn_sigs.contains_key(&candidate) {
                        break candidate;
                    }
                };
                let method_params: Vec<Ty> = method
                    .params
                    .iter()
                    .map(|param| self.lower_ty(&param.ty))
                    .collect();
                let method_return_ty = method
                    .return_ty
                    .as_ref()
                    .map(|ty| self.lower_ty(ty))
                    .unwrap_or(Ty::Unit);
                let has_explicit_self = method
                    .params
                    .first()
                    .is_some_and(|parameter| parameter.name == "self");
                let self_param_ty = if has_explicit_self {
                    method_params
                        .first()
                        .cloned()
                        .unwrap_or_else(|| receiver_ty.clone())
                } else {
                    receiver_ty.clone()
                };
                let lowered_params = if has_explicit_self {
                    method_params.clone()
                } else {
                    std::iter::once(receiver_ty.clone())
                        .chain(method_params.iter().cloned())
                        .collect()
                };
                self.fn_sigs
                    .insert(function_name.clone(), (lowered_params, method_return_ty));

                let mut typed_method = method.clone();
                typed_method.name = function_name.clone();
                typed_method.effect = method_effect;
                if !has_explicit_self {
                    typed_method.params.insert(
                        0,
                        ast::Param {
                            name: "self".to_string(),
                            ty: impl_block.ty.clone(),
                            default: None,
                            span: impl_block.ty.span(),
                        },
                    );
                }
                trait_impl_functions.push((typed_method, receiver_ty.clone()));
                self.trait_impl_methods.push(TraitMethodImpl {
                    trait_name: trait_name.clone(),
                    receiver_ty: receiver_ty.clone(),
                    method_name: method.name.clone(),
                    function_name,
                    effect: method_effect,
                    self_param_ty,
                    params: trait_params
                        .iter()
                        .skip(usize::from(has_explicit_self))
                        .map(|ty| substitute_trait_self(ty, &receiver_ty))
                        .collect(),
                    return_ty: substitute_trait_self(trait_return_ty, &receiver_ty),
                });
            }
            self.current_self_ty = old_self_ty;
        }

        let ui_pulse_spans = program
            .items
            .iter()
            .filter_map(|item| match unwrap_export_ref(item) {
                Item::UiPulse(pulse) => Some((pulse.name.clone(), pulse.span.clone())),
                _ => None,
            })
            .collect::<HashMap<_, _>>();

        // Pass 3: type-check each function body.
        let mut functions: Vec<Function> = Vec::new();
        for item in program.items {
            let item = unwrap_export(item);
            if let Item::Function(f) | Item::UiPulse(f) = item {
                if f.is_c_abi_export {
                    self.validate_exported_c_abi(&f);
                }
                let is_exported = f.is_c_abi_export;
                let mode = if f.is_managed {
                    Mode::Managed
                } else {
                    Mode::Native
                };
                if let Some(mut hir_fn) = self.check_function(f, false, mode) {
                    hir_fn.is_exported = is_exported;
                    functions.push(hir_fn);
                }
            } else if let Item::Task(t) = item {
                // Tasks check exactly like Unit functions; the `is_task`
                // flag routes calls through the spawn path in later stages.
                let f = FunctionDecl {
                    name: t.name.clone(),
                    effect: ast::FunctionEffect::Effectful,
                    is_async: false,
                    generic_params: Vec::new(),
                    params: t.params.clone(),
                    return_ty: None,
                    body: FunctionBody::Block(t.body.clone()),
                    span: t.span.clone(),
                    extern_abi: None,
                    link_name: None,
                    is_c_abi_export: false,
                    is_managed: false,
                };
                if let Some(hir_fn) = self.check_function(f, true, Mode::Native) {
                    functions.push(hir_fn);
                }
            } else if let Item::BareDecl(decl) = item {
                if decl.name == "_ffi" {
                    for stmt in decl.body.stmts {
                        if let ast::Stmt::Function(function) = stmt {
                            if function.extern_abi.is_some() || function.is_c_abi_export {
                                let is_c_abi_export = function.is_c_abi_export;
                                if is_c_abi_export {
                                    self.validate_exported_c_abi(&function);
                                }
                                let mode = if function.is_managed {
                                    Mode::Managed
                                } else {
                                    Mode::Native
                                };
                                if let Some(mut hir_fn) = self.check_function(function, false, mode)
                                {
                                    hir_fn.is_exported = is_c_abi_export;
                                    functions.push(hir_fn);
                                }
                            }
                        }
                    }
                } else if decl.name == "main" {
                    // Special case: treat `main` as a function even if classified as component.
                    let f = FunctionDecl {
                        name: decl.name.clone(),
                        effect: ast::FunctionEffect::Unspecified,
                        is_async: false,
                        generic_params: Vec::new(),
                        params: decl.params.clone().unwrap_or_default(),
                        return_ty: decl.return_ty.clone(),
                        body: FunctionBody::Block(decl.body.clone()),
                        span: decl.span.clone(),
                        extern_abi: None,
                        link_name: None,
                        is_c_abi_export: false,
                        is_managed: decl.is_managed,
                    };
                    if let Some(hir_fn) = self.check_function(f, false, Mode::Native) {
                        functions.push(hir_fn);
                    }
                }
            }
        }
        for (method, receiver_ty) in trait_impl_functions {
            let old_self_ty = self.current_self_ty.replace(receiver_ty);
            if let Some(function) = self.check_function(method, false, Mode::Native) {
                functions.push(function);
            }
            self.current_self_ty = old_self_ty;
        }

        let mut specialization_index = 0;
        while specialization_index < self.specialization_requests.len() {
            let (template_name, substitutions, specialized_name, call_span) =
                self.specialization_requests[specialization_index].clone();
            specialization_index += 1;
            let Some(mut function_decl) = self.generic_function_decls.get(&template_name).cloned()
            else {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "generic function `{template_name}` has no specialization template"
                    ))
                    .with_span(call_span, "cannot specialize this generic call")
                    .with_code("E0307"),
                );
                continue;
            };
            function_decl.name = specialized_name.clone();
            let old_substitutions =
                std::mem::replace(&mut self.current_type_substitutions, substitutions);
            let params = function_decl
                .params
                .iter()
                .map(|param| self.lower_ty(&param.ty))
                .collect::<Vec<_>>();
            let return_ty = function_decl
                .return_ty
                .as_ref()
                .map(|ty| self.lower_ty(ty))
                .unwrap_or(Ty::Unit);
            self.fn_sigs
                .insert(specialized_name.clone(), (params, return_ty));
            self.fn_effects
                .insert(specialized_name.clone(), function_decl.effect);
            let mode = if function_decl.is_managed {
                Mode::Managed
            } else {
                Mode::Native
            };
            if let Some(mut specialized) = self.check_function(function_decl, false, mode) {
                specialized.generic_params.clear();
                functions.push(specialized);
            }
            self.current_type_substitutions = old_substitutions;
        }

        let ui_pulses =
            collect_ui_pulses(&functions, &ui_pulse_spans, &self.ui_model_names, self.sink);

        Module {
            structs,
            enums,
            traits,
            trait_impl_methods: self
                .trait_impl_methods
                .iter()
                .map(|method| HirTraitImplMethod {
                    trait_name: method.trait_name.clone(),
                    receiver_ty: method.receiver_ty.clone(),
                    method_name: method.method_name.clone(),
                    function_name: method.function_name.clone(),
                })
                .collect(),
            constants,
            statics,
            functions,
            ui_models,
            ui_pulses,
            ui_surfaces,
            ui_binds,
            native_link_libraries,
        }
    }

    fn validate_exported_c_abi(&mut self, function: &FunctionDecl) {
        if function.extern_abi.is_some() {
            self.sink.emit(
                Diagnostic::error("an imported C function cannot be re-exported as a definition")
                    .with_span(function.span.clone(), "imported function")
                    .with_code("E0207"),
            );
            return;
        }
        if function.is_managed || function.name == "main" {
            self.sink.emit(
                Diagnostic::error(
                    "managed functions and `main` cannot be exported through the C ABI",
                )
                .with_span(function.span.clone(), "unsupported C ABI export")
                .with_code("E0207"),
            );
        }
        for param in &function.params {
            let ty = self.lower_ty(&param.ty);
            if !is_export_c_abi_type(&ty, false)
                || !has_supported_c_abi_spelling(&param.ty, false, false)
            {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "type `{ty}` is not supported in an exported C ABI parameter; aggregate values must be passed through `Ptr<T>`"
                    ))
                    .with_span(param.ty.span(), "unsupported C ABI parameter")
                    .with_code("E0207"),
                );
            }
        }
        let return_ty = function
            .return_ty
            .as_ref()
            .map(|ty| self.lower_ty(ty))
            .unwrap_or(Ty::Unit);
        if !is_export_c_abi_type(&return_ty, true)
            || function
                .return_ty
                .as_ref()
                .is_some_and(|ty| !has_supported_c_abi_spelling(ty, true, false))
        {
            let span = function
                .return_ty
                .as_ref()
                .map(TypeExpr::span)
                .unwrap_or(function.span.clone());
            self.sink.emit(
                Diagnostic::error(format!(
                    "type `{return_ty}` is not supported as an exported C ABI return value; aggregate values must be returned through `Ptr<T>`"
                ))
                .with_span(span, "unsupported C ABI return type")
                .with_code("E0207"),
            );
        }
    }

    // ── Struct / Enum lowering ────────────────────────────────────────────────

    fn lower_struct(&mut self, s: &ast::StructDecl) -> Struct {
        let fields = s
            .fields
            .iter()
            .map(|f| (f.name.clone(), self.lower_ty(&f.ty)))
            .collect();
        Struct {
            name: s.name.clone(),
            fields,
            repr_c: s.repr_c,
        }
    }

    fn lower_enum(&mut self, e: &ast::EnumDecl) -> Enum {
        let variants = e
            .variants
            .iter()
            .map(|v| {
                let tys: Vec<Ty> = v.fields.iter().map(|t| self.lower_ty(t)).collect();
                (v.name.clone(), tys)
            })
            .collect();
        Enum {
            name: e.name.clone(),
            variants,
        }
    }

    fn lower_trait(&mut self, t: &ast::TraitDecl) -> Trait {
        let methods = t
            .members
            .iter()
            .map(|m| {
                let params: Vec<Ty> = m.params.iter().map(|p| self.lower_ty(&p.ty)).collect();
                let ret = match &m.return_ty {
                    Some(t) => self.lower_ty(t),
                    None => Ty::Unit,
                };
                (m.name.clone(), (params, ret))
            })
            .collect();
        Trait {
            name: t.name.clone(),
            methods,
        }
    }

    fn verify_impl_block(&mut self, impl_block: &ast::ImplBlock) {
        if let Some(trait_ty) = &impl_block.for_trait {
            if let TypeExpr::Named(trait_name, _, _) = trait_ty {
                let receiver_ty = self.lower_ty(&impl_block.ty);
                let old_self_ty = self.current_self_ty.replace(receiver_ty.clone());
                if let Some(trait_methods) = self.trait_defs.get(trait_name).cloned() {
                    if !self
                        .trait_impls
                        .iter()
                        .any(|(implemented_trait, implemented_ty)| {
                            implemented_trait == trait_name && implemented_ty == &receiver_ty
                        })
                    {
                        self.trait_impls
                            .push((trait_name.clone(), receiver_ty.clone()));
                    }
                    for (trait_method_name, (trait_params, trait_ret)) in trait_methods {
                        let found = impl_block
                            .methods
                            .iter()
                            .find(|method| method.name == trait_method_name);
                        match found {
                            Some(impl_method) => {
                                let impl_params: Vec<Ty> = impl_method
                                    .params
                                    .iter()
                                    .map(|p| self.lower_ty(&p.ty))
                                    .collect();
                                let impl_ret = match &impl_method.return_ty {
                                    Some(t) => self.lower_ty(t),
                                    None => Ty::Unit,
                                };
                                let expected_params: Vec<Ty> = trait_params
                                    .iter()
                                    .map(|ty| substitute_trait_self(ty, &receiver_ty))
                                    .collect();
                                let expected_ret = substitute_trait_self(&trait_ret, &receiver_ty);
                                if impl_params != expected_params || impl_ret != expected_ret {
                                    self.sink.emit(
                                        Diagnostic::error(format!(
                                            "method `{}` signature mismatch in impl of trait `{}`",
                                            trait_method_name, trait_name
                                        ))
                                        .with_span(impl_method.span.clone(), "here")
                                        .with_code("E0302"),
                                    );
                                }
                            }
                            None => {
                                self.sink.emit(
                                    Diagnostic::error(format!(
                                        "missing method `{}` in impl of trait `{}`",
                                        trait_method_name, trait_name
                                    ))
                                    .with_span(impl_block.span.clone(), "here")
                                    .with_code("E0300"),
                                );
                            }
                        }
                    }
                } else {
                    self.sink.emit(
                        Diagnostic::error(format!("trait `{}` not found", trait_name))
                            .with_span(trait_ty.clone().span(), "here")
                            .with_code("E0301"),
                    );
                }
                self.current_self_ty = old_self_ty;
            }
        }
        // Inherent impl blocks (no for_trait) are allowed without verification for now
    }

    // ── Type lowering: ast::TypeExpr → Ty ────────────────────────────────────

    fn validate_type_aliases(&mut self) {
        let alias_names: HashSet<String> = self.type_aliases.keys().cloned().collect();
        let aliases = self.type_aliases.clone();
        let mut visited = HashSet::new();
        let mut reported = HashSet::new();
        for name in aliases.keys() {
            let mut visiting = Vec::new();
            if let Some(cycle) =
                find_alias_cycle(name, &aliases, &alias_names, &mut visiting, &mut visited)
            {
                if let Some(first) = cycle.iter().min() {
                    if reported.insert(first.clone()) {
                        if let Some(alias) = aliases.get(first) {
                            self.sink.emit(
                                Diagnostic::error(format!(
                                    "type aliases form a recursive cycle: {}",
                                    cycle.join(" -> ")
                                ))
                                .with_span(alias.span.clone(), "alias in the cycle")
                                .with_code("E0208"),
                            );
                        }
                    }
                }
            }
        }
    }

    fn lower_ty(&mut self, ty: &TypeExpr) -> Ty {
        let substitutions = self.current_type_substitutions.clone();
        self.lower_ty_with_aliases(ty, &substitutions, &mut HashSet::new())
    }

    fn lower_ty_with_aliases(
        &mut self,
        ty: &TypeExpr,
        substitutions: &HashMap<String, Ty>,
        expanding: &mut HashSet<String>,
    ) -> Ty {
        match ty {
            TypeExpr::Named(name, args, _) => {
                if name == "World" && args.is_empty() {
                    return Ty::Named("World".to_string(), Vec::new());
                }
                if args.is_empty() {
                    if let Some(substitution) = substitutions.get(name) {
                        return substitution.clone();
                    }
                }
                if name == "Self" && args.is_empty() {
                    return self
                        .current_self_ty
                        .clone()
                        .unwrap_or_else(|| Ty::Named("Self".to_string(), Vec::new()));
                }
                let lowered_args: Vec<Ty> = args
                    .iter()
                    .map(|arg| self.lower_ty_with_aliases(arg, substitutions, expanding))
                    .collect();
                if let Some(alias) = self.type_aliases.get(name).cloned() {
                    if alias.generic_params.len() != lowered_args.len() {
                        self.sink.emit(
                            Diagnostic::error(format!(
                                "type alias `{name}` expects {} type argument(s), found {}",
                                alias.generic_params.len(),
                                lowered_args.len()
                            ))
                            .with_span(ty.span(), "type alias used here")
                            .with_code("E0208"),
                        );
                        return Ty::Error;
                    }
                    if !expanding.insert(name.clone()) {
                        return Ty::Error;
                    }
                    let alias_substitutions: HashMap<String, Ty> = alias
                        .generic_params
                        .iter()
                        .zip(lowered_args)
                        .map(|(param, arg)| (param.name.clone(), arg))
                        .collect();
                    let target =
                        self.lower_ty_with_aliases(&alias.target, &alias_substitutions, expanding);
                    expanding.remove(name);
                    return target;
                }
                match name.as_str() {
                    "Int" | "Int64" | "Int128" => Ty::Int,
                    "Int8" => Ty::Int8,
                    "Int16" => Ty::Int16,
                    "Int32" => Ty::Int32,
                    "UInt" | "UInt64" | "UInt128" => Ty::UInt,
                    "UInt8" => Ty::UInt8,
                    "UInt16" => Ty::UInt16,
                    "UInt32" => Ty::UInt32,
                    "Float" | "Float64" => Ty::Float,
                    "Float32" => Ty::Float32,
                    "Bool" => Ty::Bool,
                    "Char" => Ty::Char,
                    "String" => Ty::String,
                    "Unit" => Ty::Unit,
                    "Option" => {
                        let inner = lowered_args.into_iter().next().unwrap_or(Ty::Unknown);
                        Ty::Option(Box::new(inner))
                    }
                    "List" => {
                        let inner = lowered_args.into_iter().next().unwrap_or(Ty::Unknown);
                        Ty::List(Box::new(inner))
                    }
                    "Result" => {
                        let mut it = lowered_args.into_iter();
                        let ok = it.next().unwrap_or(Ty::Unknown);
                        let err = it.next().unwrap_or(Ty::Unknown);
                        Ty::Result(Box::new(ok), Box::new(err))
                    }
                    _ => Ty::Named(name.clone(), lowered_args),
                }
            }
            TypeExpr::Tuple(elems, _) => Ty::Tuple(
                elems
                    .iter()
                    .map(|elem| self.lower_ty_with_aliases(elem, substitutions, expanding))
                    .collect(),
            ),
            TypeExpr::Collection(inner, _) => Ty::List(Box::new(self.lower_ty_with_aliases(
                inner,
                substitutions,
                expanding,
            ))),
            TypeExpr::FixedArray(inner, len, _) => Ty::FixedArray(
                Box::new(self.lower_ty_with_aliases(inner, substitutions, expanding)),
                *len,
            ),
            TypeExpr::Function(params, ret, _) => {
                let param_tys: Vec<Ty> = params
                    .iter()
                    .map(|param| self.lower_ty_with_aliases(param, substitutions, expanding))
                    .collect();
                Ty::Fn(
                    param_tys,
                    Box::new(self.lower_ty_with_aliases(ret, substitutions, expanding)),
                )
            }
            TypeExpr::CFunction(params, ret, _) => {
                let param_tys: Vec<Ty> = params
                    .iter()
                    .map(|param| self.lower_ty_with_aliases(param, substitutions, expanding))
                    .collect();
                let ret_ty = self.lower_ty_with_aliases(ret, substitutions, expanding);
                Ty::Named(
                    "CFunction".to_string(),
                    vec![Ty::Fn(param_tys, Box::new(ret_ty))],
                )
            }
            TypeExpr::Pointer(inner, is_mut, _) => Ty::Pointer(
                Box::new(self.lower_ty_with_aliases(inner, substitutions, expanding)),
                *is_mut,
            ),
            TypeExpr::Reference(inner, is_mut, _) => Ty::Reference(
                Box::new(self.lower_ty_with_aliases(inner, substitutions, expanding)),
                *is_mut,
            ),
        }
    }

    // ── Function checking ─────────────────────────────────────────────────────

    fn check_function(&mut self, f: FunctionDecl, is_task: bool, mode: Mode) -> Option<Function> {
        let previous_generic_params =
            std::mem::replace(&mut self.current_generic_params, f.generic_params.clone());
        let previous_effect = self.current_effect;
        let previous_await_allowed = self.await_allowed;
        let previous_async = self.current_async;
        let previous_task_group_depth = self.task_group_depth;
        let previous_spawn_target_span = self.spawn_target_span.clone();
        self.current_effect = f.effect;
        self.await_allowed = f.is_async || f.effect == ast::FunctionEffect::Unspecified;
        self.current_async = f.is_async;
        self.task_group_depth = 0;
        self.spawn_target_span = None;
        if !f.generic_params.is_empty() && (f.extern_abi.is_some() || f.is_c_abi_export) {
            self.sink.emit(
                Diagnostic::error(
                    "generic functions cannot be imported from or exported through the C ABI",
                )
                .with_span(f.span.clone(), "generic ABI declaration")
                .with_code("E0207"),
            );
        }
        for generic_param in &f.generic_params {
            for bound in &generic_param.bounds {
                if !builtin_trait_name(bound) && !self.trait_defs.contains_key(bound) {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "generic parameter `{}` has unknown trait bound `{bound}`",
                            generic_param.name
                        ))
                        .with_span(generic_param.span.clone(), "unknown trait bound")
                        .with_code("E0301"),
                    );
                }
            }
        }
        if f.is_async {
            self.sink.emit(
                Diagnostic::error(
                    "async shifts require structured task-group lowering, which is not yet available",
                )
                .with_span(f.span.clone(), "async execution is unavailable")
                .with_code("E0212"),
            );
        }
        // Validate: every parameter must have a type annotation (always true
        // for our AST since `Param.ty: TypeExpr` is not optional).
        // Validate: return type must be annotated (E0202 if missing and body
        // is not trivially Unit).
        let return_ty = match &f.return_ty {
            Some(t) => self.lower_ty(t),
            None => {
                // No return type annotation.  For M0 we allow this and treat
                // the function as returning Unit — but we do NOT infer across
                // the boundary.  TYPE_SYSTEM.md §13 says annotations are
                // mandatory for non-Unit returns; we emit a warning-level
                // note rather than an error since many fixture functions omit
                // `-> ()` for Unit-returning functions.
                Ty::Unit
            }
        };

        // A nested `fn` starts outside all loops: a `break` inside it must
        // not see the outer function's loop nesting.
        self.loop_depth = 0;

        // Build the local environment seeded with parameters.
        let params: Vec<(String, Ty)> = f
            .params
            .iter()
            .map(|p| (p.name.clone(), self.lower_ty(&p.ty)))
            .collect();

        if f.extern_abi.is_some() {
            for (param, (_, ty)) in f.params.iter().zip(&params) {
                if !is_c_abi_type(ty, false)
                    || !has_supported_c_abi_spelling(&param.ty, false, true)
                {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "type `{ty}` is not supported in a C ABI parameter; aggregate values must be passed through `Ptr<T>`"
                        ))
                        .with_span(param.ty.span(), "unsupported C ABI parameter")
                        .with_code("E0207"),
                    );
                }
            }
            if !is_c_abi_type(&return_ty, true)
                || f.return_ty
                    .as_ref()
                    .is_some_and(|ty| !has_supported_c_abi_spelling(ty, true, true))
            {
                let span = f
                    .return_ty
                    .as_ref()
                    .map(TypeExpr::span)
                    .unwrap_or(f.span.clone());
                self.sink.emit(
                    Diagnostic::error(format!(
                        "type `{return_ty}` is not supported as a C ABI return value; aggregate values must be returned through `Ptr<T>`"
                    ))
                    .with_span(span, "unsupported C ABI return type")
                    .with_code("E0207"),
                );
            }
        }

        let mut env = LocalEnv::new(&params, &return_ty);
        for (name, ty) in &self.const_types {
            env.bind(name.clone(), ty.clone());
        }

        // Type-check the body.
        let typed_body = if f.extern_abi.is_some() {
            Vec::new()
        } else {
            match &f.body {
                FunctionBody::Block(block) => {
                    let mut stmts = self.check_block(block, &mut env);
                    // Check that the last expression statement type-checks against
                    // the declared return type (implicit return at end of block).
                    if let Some(last) = stmts.last_mut() {
                        if let TypedStmtKind::Expr(expr) = &mut last.kind {
                            coerce_numeric_literal(expr, &return_ty);
                            last.ty = expr.ty.clone();
                            // Only check if the return type is not Unit — a plain
                            // expression statement in a Unit function is fine.
                            if return_ty != Ty::Unit && !last.ty.compatible_with(&return_ty) {
                                self.emit_mismatch(
                                    &return_ty,
                                    &last.ty,
                                    &last.span,
                                    "implicit return value",
                                );
                            }
                        }
                    }
                    stmts
                }
                FunctionBody::Expr(expr) => {
                    // Single-expression body — treat as `return expr`.
                    let expr_span = expr.span();
                    let mut typed_expr = self.infer_expr_with_expected(expr, &mut env, &return_ty);
                    coerce_numeric_literal(&mut typed_expr, &return_ty);
                    // Check return type compatibility.
                    if !typed_expr.ty.compatible_with(&return_ty) {
                        self.emit_mismatch(
                            &return_ty,
                            &typed_expr.ty,
                            &expr_span,
                            "single-expression body type",
                        );
                    }
                    vec![TypedStmt {
                        ty: typed_expr.ty.clone(),
                        kind: TypedStmtKind::Return(Some(typed_expr)),
                        span: expr_span,
                    }]
                }
            }
        };

        self.current_effect = previous_effect;
        self.await_allowed = previous_await_allowed;
        self.current_async = previous_async;
        self.task_group_depth = previous_task_group_depth;
        self.spawn_target_span = previous_spawn_target_span;
        self.current_generic_params = previous_generic_params;
        Some(Function {
            name: f.name.clone(),
            generic_params: f.generic_params.clone(),
            params,
            return_ty,
            body: typed_body,
            mode,
            is_task,
            is_async: f.is_async,
            is_extern: f.extern_abi.is_some(),
            is_exported: false,
        })
    }

    fn emit_effect_error(&mut self, span: &Span, message: String) {
        self.sink.emit(
            Diagnostic::error(message)
                .with_span(span.clone(), "effect is not allowed in a `derive`")
                .with_code("E0208"),
        );
    }

    fn check_call_effect(&mut self, call: &ast::CallExpr, env: &LocalEnv) {
        if self.current_effect != ast::FunctionEffect::Pure {
            return;
        }

        let (name, is_pure) = match call.callee.as_ref() {
            Expr::Ident(name, _) => {
                let is_constructor = matches!(name.as_str(), "Some" | "None" | "Ok" | "Err");
                let is_archetype_constructor =
                    matches!(self.type_defs.get(name.as_str()), Some(TypeDef::Struct(_)));
                let is_function_parameter = matches!(env.lookup(name), Some(Ty::Fn(_, _)));
                let is_pure = is_constructor
                    || is_archetype_constructor
                    || is_function_parameter
                    || self.fn_effects.get(name) == Some(&ast::FunctionEffect::Pure);
                (name.clone(), is_pure)
            }
            Expr::Member(member) => {
                let is_variant = matches!(member.field.as_str(), "Some" | "None" | "Ok" | "Err")
                    || self.enum_variants.contains_key(&member.field)
                    || self.enum_payload_variants.contains_key(&member.field);
                let method_implementations: Vec<_> = self
                    .trait_impl_methods
                    .iter()
                    .filter(|implementation| implementation.method_name == member.field)
                    .collect();
                let method_is_pure = if method_implementations.is_empty() {
                    is_pure_method(&member.field)
                } else {
                    method_implementations
                        .iter()
                        .all(|implementation| implementation.effect == ast::FunctionEffect::Pure)
                };
                let is_pure = is_variant || method_is_pure;
                (member.field.clone(), is_pure)
            }
            _ => ("indirect call".to_string(), false),
        };
        if !is_pure {
            self.emit_effect_error(
                &call.span,
                format!("`derive` cannot call effectful or unverified function `{name}`"),
            );
        }
    }

    // ── Block / statement checking ────────────────────────────────────────────

    fn check_ui_surfaces(
        &mut self,
        items: &[Item],
    ) -> (Vec<hir::items::UiSurface>, Vec<hir::items::UiBind>) {
        if !self.ui_provider_enabled {
            return (Vec::new(), Vec::new());
        }
        let mut surfaces = Vec::new();
        for item in items {
            let Item::UiSurface(surface) = unwrap_export_ref(item) else {
                continue;
            };
            let Some(signature) = self.ui_surfaces.get(&surface.name) else {
                continue;
            };
            let params = signature.params.clone();
            let mut env = LocalEnv::new(&params, &Ty::Unit);
            let body = surface
                .body
                .stmts
                .iter()
                .filter_map(|stmt| self.check_ui_stmt(stmt, &mut env, None))
                .collect();
            surfaces.push(hir::items::UiSurface {
                name: surface.name.clone(),
                params,
                body,
                span: surface.span.clone(),
            });
        }
        let mut binds = Vec::new();
        for item in items {
            let Item::UiBind(binding) = unwrap_export_ref(item) else {
                continue;
            };
            if let Some(bind) = self.check_ui_bind(binding) {
                binds.push(bind);
            }
        }
        (surfaces, binds)
    }

    fn check_ui_bind(&mut self, binding: &ast::UiBindDecl) -> Option<hir::items::UiBind> {
        let Expr::Call(call) = &binding.target else {
            self.emit_ui_error(
                &binding.target.span(),
                "a UI bind target must call a declared surface",
            );
            return None;
        };
        let Expr::Ident(surface_name, _) = call.callee.as_ref() else {
            self.emit_ui_error(&call.span, "a UI bind target must name a surface");
            return None;
        };
        let Some(signature) = self.ui_surfaces.get(surface_name) else {
            self.emit_ui_error(
                &call.span,
                &format!("UI bind target `{surface_name}` is not a declared surface"),
            );
            return None;
        };
        let params = signature.params.clone();
        let mut supplied = HashSet::new();
        let mut env = LocalEnv::new(&[], &Ty::Unit);
        let mut bound_models = 0;
        let mut model_name = None;
        let mut arguments = Vec::new();
        let mut theme = None;
        let mut theme_supplied = false;
        for (index, arg) in call.args.iter().enumerate() {
            let label = arg
                .label
                .as_deref()
                .or_else(|| params.get(index).map(|(param, _)| param.as_str()));
            let Some(label) = label else {
                self.emit_ui_error(&arg.span, "too many arguments for the bound surface");
                self.infer_expr(&arg.value, &mut env);
                continue;
            };
            if label == "theme" {
                if theme_supplied {
                    self.emit_ui_error(&arg.span, "UI bind receives `theme` more than once");
                }
                theme_supplied = true;
                let expected = Ty::Named("Theme".into(), Vec::new());
                let value = self.infer_expr(&arg.value, &mut env);
                if !value.ty.compatible_with(&expected) {
                    self.emit_mismatch(&expected, &value.ty, &arg.span, "UI bind theme");
                }
                theme = Some(value);
                continue;
            }
            let Some((_, expected)) = params.iter().find(|(param, _)| param == label) else {
                self.emit_ui_error(
                    &arg.span,
                    &format!("surface `{surface_name}` has no parameter `{label}`"),
                );
                self.infer_expr(&arg.value, &mut env);
                continue;
            };
            if !supplied.insert(label.to_string()) {
                self.emit_ui_error(
                    &arg.span,
                    &format!("surface parameter `{label}` is supplied more than once"),
                );
                continue;
            }
            let is_model_argument = matches!(
                &arg.value,
                Expr::Ident(model, _)
                    if self.ui_model_names.contains(model)
                        && matches!(expected, Ty::Named(expected_model, _) if expected_model == model)
            );
            let actual = match &arg.value {
                Expr::Ident(model, span)
                    if self.ui_model_names.contains(model)
                        && matches!(expected, Ty::Named(expected_model, _) if expected_model == model) =>
                {
                    bound_models += 1;
                    model_name = Some(model.clone());
                    TypedExpr {
                        ty: expected.clone(),
                        kind: TypedExprKind::Ident(model.clone()),
                        span: span.clone(),
                    }
                }
                _ => self.infer_expr(&arg.value, &mut env),
            };
            let coercion = self.ui_property_coercion(expected, &actual, &arg.span);
            if coercion.is_none() && !actual.ty.compatible_with(expected) {
                self.emit_mismatch(expected, &actual.ty, &arg.span, "UI bind model argument");
            }
            if !is_model_argument {
                arguments.push(hir::items::UiProperty {
                    name: label.to_string(),
                    ty: expected.clone(),
                    value: actual,
                    coercion,
                });
            }
        }
        for (param, _) in &params {
            if !supplied.contains(param) {
                self.emit_ui_error(
                    &call.span,
                    &format!("UI bind is missing surface parameter `{param}`"),
                );
            }
        }
        if bound_models != 1 {
            self.emit_ui_error(
                &call.span,
                "a v1 `bind` must create exactly one UI model instance",
            );
        }
        if binding.body.stmts.len() != 1 {
            self.emit_ui_error(
                &binding.body.span,
                "a UI bind must contain exactly one window host",
            );
        }
        let mut title = None;
        let mut width = None;
        let mut height = None;
        for stmt in &binding.body.stmts {
            let Stmt::Expr(Expr::Call(host)) = stmt else {
                self.emit_ui_error(
                    &ui_stmt_span(stmt),
                    "a UI bind body must contain a `window` host call",
                );
                continue;
            };
            if !matches!(host.callee.as_ref(), Expr::Ident(name, _) if name == "window") {
                self.emit_ui_error(
                    &host.span,
                    "a UI bind body must contain a `window` host call",
                );
                for arg in &host.args {
                    self.infer_expr(&arg.value, &mut env);
                }
                continue;
            }
            let mut supplied = HashSet::new();
            for (index, arg) in host.args.iter().enumerate() {
                let label =
                    arg.label
                        .as_deref()
                        .or_else(|| if index == 0 { Some("title") } else { None });
                let Some(label) = label else {
                    self.emit_ui_error(&arg.span, "only the `window` title may be positional");
                    self.infer_expr(&arg.value, &mut env);
                    continue;
                };
                let expected = match label {
                    "title" => Ty::String,
                    "width" | "height" => Ty::Float,
                    _ => {
                        self.emit_ui_error(
                            &arg.span,
                            &format!("a v1 `window` host has no property `{label}`"),
                        );
                        self.infer_expr(&arg.value, &mut env);
                        continue;
                    }
                };
                if !supplied.insert(label.to_string()) {
                    self.emit_ui_error(
                        &arg.span,
                        &format!("window property `{label}` is supplied more than once"),
                    );
                }
                let mut value = self.infer_expr(&arg.value, &mut env);
                coerce_numeric_literal(&mut value, &expected);
                if !value.ty.compatible_with(&expected) {
                    self.emit_mismatch(&expected, &value.ty, &arg.span, "window property");
                }
                match label {
                    "title" => title = Some(value),
                    "width" => width = Some(value),
                    "height" => height = Some(value),
                    _ => {}
                }
            }
            if !supplied.contains("title") {
                self.emit_ui_error(&host.span, "a v1 `window` host requires a String title");
            }
        }
        Some(hir::items::UiBind {
            surface: surface_name.clone(),
            model: model_name,
            arguments,
            theme,
            title,
            width,
            height,
            span: binding.span.clone(),
        })
    }

    fn check_ui_stmt(
        &mut self,
        stmt: &Stmt,
        env: &mut LocalEnv,
        parent: Option<&str>,
    ) -> Option<hir::items::UiNode> {
        match stmt {
            Stmt::Expr(Expr::Call(call)) => self.check_ui_call(call, env, parent),
            Stmt::UiFor(builder) if parent == Some("lazy_column") => {
                let iterable = self.infer_expr(&builder.iterable, env);
                let item_ty = match &iterable.ty {
                    Ty::List(inner) => (**inner).clone(),
                    Ty::Unknown | Ty::Error => Ty::Unknown,
                    other => {
                        self.sink.emit(
                            Diagnostic::error(format!(
                                "`lazy_column` rows require a list, found `{other}`"
                            ))
                            .with_span(builder.iterable.span(), "row source")
                            .with_code("E0200"),
                        );
                        Ty::Error
                    }
                };
                let mut row_env = env.child();
                row_env.bind(builder.binding.clone(), item_ty.clone());
                let key = self.infer_expr(&builder.key, &mut row_env);
                if !matches!(key.ty, Ty::Int | Ty::String | Ty::Unknown | Ty::Error) {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "keyed UI rows require an `Int` or `String` key, found `{}`",
                            key.ty
                        ))
                        .with_span(builder.key.span(), "row key")
                        .with_code("E0200"),
                    );
                }
                let body = builder
                    .body
                    .stmts
                    .iter()
                    .filter_map(|child| {
                        self.check_ui_stmt(child, &mut row_env, Some("row_builder"))
                    })
                    .collect();
                Some(hir::items::UiNode::For {
                    binding: builder.binding.clone(),
                    item_ty,
                    iterable,
                    key,
                    body,
                    span: builder.span.clone(),
                })
            }
            Stmt::UiFor(builder) => {
                self.emit_ui_error(
                    &builder.span,
                    "keyed `for` rows are only valid as direct children of `lazy_column`",
                );
                None
            }
            _ => {
                self.emit_ui_error(
                    &ui_stmt_span(stmt),
                    "UI surfaces may contain component calls and typed event blocks only",
                );
                None
            }
        }
    }

    fn check_ui_call(
        &mut self,
        call: &ast::CallExpr,
        env: &mut LocalEnv,
        parent: Option<&str>,
    ) -> Option<hir::items::UiNode> {
        let Expr::Ident(name, _) = call.callee.as_ref() else {
            self.emit_ui_error(&call.span, "UI component calls must use a component name");
            for arg in &call.args {
                self.infer_expr(&arg.value, env);
            }
            return None;
        };
        if let Some(spec) = ui_component_spec(name) {
            if name == "positioned" && parent != Some("stack") {
                self.emit_ui_error(
                    &call.span,
                    "`positioned` is only valid as a direct child of `stack`",
                );
            }
            let properties = self.check_ui_component_args(call, name, &spec, env);
            let (children, events) = self.check_ui_component_children(call, name, &spec, env);
            return Some(hir::items::UiNode::Component {
                name: name.clone(),
                properties,
                children,
                events,
                span: call.span.clone(),
            });
        }
        if let Some(signature) = self.ui_surfaces.get(name) {
            let params = signature.params.clone();
            let properties = self.check_ui_surface_args(call, name, &params, env);
            if call.trailing_block.is_some() {
                self.emit_ui_error(
                    &call.span,
                    "a surface call uses its declared tree and cannot take an inline child block",
                );
            }
            return Some(hir::items::UiNode::Surface {
                name: name.clone(),
                properties,
                span: call.span.clone(),
            });
        }
        self.emit_ui_error(
            &call.span,
            &format!("unknown UI component or surface `{name}`"),
        );
        for arg in &call.args {
            self.infer_expr(&arg.value, env);
        }
        if let Some(block) = &call.trailing_block {
            for stmt in &block.stmts {
                self.check_ui_stmt(stmt, env, Some(name));
            }
        }
        None
    }

    fn check_ui_component_args(
        &mut self,
        call: &ast::CallExpr,
        name: &str,
        spec: &UiComponentSpec,
        env: &mut LocalEnv,
    ) -> Vec<hir::items::UiProperty> {
        let mut supplied = HashSet::new();
        let mut properties = Vec::new();
        for arg in &call.args {
            let Some(label) = arg.label.as_deref() else {
                self.sink.emit(
                    Diagnostic::error(format!("UI component `{name}` properties must be named"))
                        .with_span(arg.span.clone(), "expected `property: value`")
                        .with_code("E0200"),
                );
                self.infer_expr(&arg.value, env);
                continue;
            };
            let Some(property) = spec
                .properties
                .iter()
                .find(|property| property.name == label)
            else {
                self.sink.emit(
                    Diagnostic::error(format!("UI component `{name}` has no property `{label}`"))
                        .with_span(arg.span.clone(), "unknown component property")
                        .with_code("E0200"),
                );
                self.infer_expr(&arg.value, env);
                continue;
            };
            if !supplied.insert(label.to_string()) {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "UI component `{name}` receives property `{label}` more than once"
                    ))
                    .with_span(arg.span.clone(), "duplicate component property")
                    .with_code("E0200"),
                );
            }
            let expected = self.ui_property_type(property.ty);
            let mut value = self.infer_expr(&arg.value, env);
            coerce_numeric_literal(&mut value, &expected);
            let coercion = self.ui_property_coercion(&expected, &value, &arg.span);
            if coercion.is_none() && !value.ty.compatible_with(&expected) {
                self.emit_mismatch(&expected, &value.ty, &arg.span, "UI component property");
            }
            if label == "options" {
                self.check_static_choice_ids(&arg.value);
            }
            properties.push(hir::items::UiProperty {
                name: label.to_string(),
                ty: expected,
                value,
                coercion,
            });
        }
        for property in &spec.properties {
            if !property.optional && !supplied.contains(property.name) {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "UI component `{name}` requires property `{}`",
                        property.name
                    ))
                    .with_span(call.span.clone(), "missing required property")
                    .with_code("E0200"),
                );
            }
        }
        properties
    }

    fn check_static_choice_ids(&mut self, expression: &Expr) {
        let Expr::ListLit(list) = expression else {
            return;
        };
        let mut ids = HashMap::<String, Span>::new();
        for choice in &list.elements {
            let Expr::Call(call) = choice else {
                continue;
            };
            if !matches!(call.callee.as_ref(), Expr::Ident(name, _) if name == "Choice") {
                continue;
            }
            let Some(id) = call
                .args
                .iter()
                .find(|arg| arg.label.as_deref() == Some("id"))
            else {
                continue;
            };
            let Expr::Literal(Literal::String(id), span) = &id.value else {
                continue;
            };
            if ids.insert(id.clone(), span.clone()).is_some() {
                self.emit_ui_error(span, "select choice IDs must be unique");
            }
        }
    }

    fn ui_property_type(&self, property: UiPropertyType) -> Ty {
        match property {
            UiPropertyType::Int => Ty::Int,
            UiPropertyType::Float => Ty::Float,
            UiPropertyType::Bool => Ty::Bool,
            UiPropertyType::String => Ty::String,
            UiPropertyType::Space => Ty::Named("Space".into(), Vec::new()),
            UiPropertyType::Tone => Ty::Named("Tone".into(), Vec::new()),
            UiPropertyType::Projection => Ty::Named("Projection".into(), Vec::new()),
            UiPropertyType::IconName => Ty::Named("IconName".into(), Vec::new()),
            UiPropertyType::AssetRef => Ty::Named("AssetRef".into(), Vec::new()),
            UiPropertyType::Choices => Ty::List(Box::new(Ty::Named("Choice".into(), Vec::new()))),
        }
    }

    fn ui_property_coercion(
        &mut self,
        expected: &Ty,
        value: &TypedExpr,
        span: &Span,
    ) -> Option<hir::items::UiValueCoercion> {
        let coercion = match expected {
            Ty::Named(name, _) if name == "IconName" && value.ty == Ty::String => {
                Some(hir::items::UiValueCoercion::IconName)
            }
            Ty::Named(name, _) if name == "AssetRef" && value.ty == Ty::String => {
                Some(hir::items::UiValueCoercion::AssetRef)
            }
            _ => None,
        }?;

        if let TypedExprKind::StringLit(value) = &value.kind {
            if !coercion.is_valid(value) {
                let message = match coercion {
                    hir::items::UiValueCoercion::IconName => {
                        "icon name is invalid under the registered icon ID rules"
                    }
                    hir::items::UiValueCoercion::AssetRef => {
                        "asset path must be relative and must not contain parent traversal"
                    }
                };
                self.emit_ui_error(span, message);
            }
        }
        Some(coercion)
    }

    fn check_ui_surface_args(
        &mut self,
        call: &ast::CallExpr,
        name: &str,
        params: &[(String, Ty)],
        env: &mut LocalEnv,
    ) -> Vec<hir::items::UiProperty> {
        let mut supplied = HashSet::new();
        let mut properties = Vec::new();
        for arg in &call.args {
            let Some(label) = arg.label.as_deref() else {
                self.sink.emit(
                    Diagnostic::error(format!("UI surface `{name}` arguments must be named"))
                        .with_span(arg.span.clone(), "expected `parameter: value`")
                        .with_code("E0200"),
                );
                self.infer_expr(&arg.value, env);
                continue;
            };
            let Some((_, expected)) = params.iter().find(|(param, _)| param == label) else {
                self.sink.emit(
                    Diagnostic::error(format!("UI surface `{name}` has no parameter `{label}`"))
                        .with_span(arg.span.clone(), "unknown surface parameter")
                        .with_code("E0200"),
                );
                self.infer_expr(&arg.value, env);
                continue;
            };
            if !supplied.insert(label.to_string()) {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "UI surface `{name}` receives parameter `{label}` more than once"
                    ))
                    .with_span(arg.span.clone(), "duplicate surface argument")
                    .with_code("E0200"),
                );
            }
            let mut value = self.infer_expr(&arg.value, env);
            coerce_numeric_literal(&mut value, expected);
            let coercion = self.ui_property_coercion(expected, &value, &arg.span);
            if coercion.is_none() && !value.ty.compatible_with(expected) {
                self.emit_mismatch(expected, &value.ty, &arg.span, "UI surface argument");
            }
            properties.push(hir::items::UiProperty {
                name: label.to_string(),
                ty: expected.clone(),
                value,
                coercion,
            });
        }
        for (param, _) in params {
            if !supplied.contains(param) {
                self.sink.emit(
                    Diagnostic::error(format!("UI surface `{name}` requires parameter `{param}`"))
                        .with_span(call.span.clone(), "missing surface argument")
                        .with_code("E0200"),
                );
            }
        }
        properties
    }

    fn check_ui_component_children(
        &mut self,
        call: &ast::CallExpr,
        name: &str,
        spec: &UiComponentSpec,
        env: &mut LocalEnv,
    ) -> (Vec<hir::items::UiNode>, Vec<hir::items::UiEvent>) {
        let Some(block) = &call.trailing_block else {
            if matches!(spec.children, UiChildren::One | UiChildren::KeyedRows) {
                self.emit_ui_error(&call.span, &format!("`{name}` requires a child block"));
            }
            return (Vec::new(), Vec::new());
        };
        let mut events = HashSet::new();
        let mut children = Vec::new();
        let mut rows = Vec::new();
        let mut typed_events = Vec::new();
        for stmt in &block.stmts {
            match stmt {
                Stmt::UiEvent(handler) => {
                    if !spec.events.contains(&handler.event.as_str()) {
                        self.emit_ui_error(
                            &handler.span,
                            &format!("`{name}` does not support `{}` events", handler.event),
                        );
                    }
                    if !events.insert(handler.event.as_str()) {
                        self.emit_ui_error(
                            &handler.span,
                            &format!("`{name}` has more than one `{}` handler", handler.event),
                        );
                    }
                    if let Some(event) = self.check_ui_event(name, handler, env) {
                        typed_events.push(event);
                    }
                }
                Stmt::UiFor(builder) => rows.push(builder),
                Stmt::Expr(Expr::Call(child)) => children.push(child),
                _ => self.emit_ui_error(
                    &ui_stmt_span(stmt),
                    "component blocks may contain child calls and typed event blocks only",
                ),
            }
        }
        match spec.children {
            UiChildren::Leaf if !children.is_empty() || !rows.is_empty() => self.emit_ui_error(
                &block.span,
                &format!("`{name}` does not accept child components"),
            ),
            UiChildren::One if children.len() != 1 || !rows.is_empty() => self.emit_ui_error(
                &block.span,
                &format!("`{name}` requires exactly one child component"),
            ),
            UiChildren::KeyedRows if !children.is_empty() || rows.len() != 1 => self.emit_ui_error(
                &block.span,
                "`lazy_column` requires exactly one keyed `for` row builder",
            ),
            UiChildren::Many if !rows.is_empty() => self.emit_ui_error(
                &block.span,
                "keyed `for` row builders are only valid inside `lazy_column`",
            ),
            _ => {}
        }
        let mut typed_children = Vec::new();
        for child in children {
            if let Some(child) = self.check_ui_call(child, env, Some(name)) {
                typed_children.push(child);
            }
        }
        let mut typed_rows = Vec::new();
        for row in rows {
            if spec.children == UiChildren::KeyedRows {
                if let Some(row) =
                    self.check_ui_stmt(&Stmt::UiFor((*row).clone()), env, Some("lazy_column"))
                {
                    typed_rows.push(row);
                }
            }
        }
        typed_children.extend(typed_rows);
        (typed_children, typed_events)
    }

    fn check_ui_event(
        &mut self,
        component: &str,
        handler: &ast::UiEventHandler,
        env: &LocalEnv,
    ) -> Option<hir::items::UiEvent> {
        let Some(payload_ty) = self.ui_event_type(component, &handler.event) else {
            return None;
        };
        if handler.params.len() != 1 {
            self.emit_ui_error(
                &handler.span,
                &format!(
                    "`{}` handlers require exactly one typed event parameter",
                    handler.event
                ),
            );
        }
        let mut event_env = LocalEnv::new(&[], &Ty::Unknown);
        let mut names = HashSet::new();
        let mut typed_captures = Vec::new();
        for capture in &handler.captures {
            if !names.insert(capture.name.as_str()) {
                self.emit_ui_error(&capture.span, "event capture is listed more than once");
                continue;
            }
            let Some(binding) = env.lookup_binding(&capture.name) else {
                self.emit_unknown_ident(&capture.name, &capture.span, env);
                continue;
            };
            match capture.mode {
                ast::CaptureMode::Mutable => {
                    if !matches!(
                        &binding.ty,
                        Ty::Named(model, _) if self.ui_model_names.contains(model)
                    ) {
                        self.emit_ui_error(
                            &capture.span,
                            "mutable event captures must name a UI model",
                        );
                    }
                    event_env.bind_mut(
                        capture.name.clone(),
                        Ty::Reference(Box::new(binding.ty.clone()), true),
                    );
                    typed_captures.push(hir::items::UiCapture {
                        name: capture.name.clone(),
                        mode: capture.mode.clone(),
                        ty: binding.ty.clone(),
                        value: None,
                        span: capture.span.clone(),
                    });
                }
                ast::CaptureMode::Shared => {
                    self.emit_ui_error(
                        &capture.span,
                        "shared-reference event captures are not supported; use `&mut model` or `copy`",
                    );
                    event_env.bind(capture.name.clone(), binding.ty.clone());
                    typed_captures.push(hir::items::UiCapture {
                        name: capture.name.clone(),
                        mode: capture.mode.clone(),
                        ty: binding.ty.clone(),
                        value: None,
                        span: capture.span.clone(),
                    });
                }
                ast::CaptureMode::Value => {
                    if !self.ui_type_is_copy(&binding.ty) {
                        self.emit_ui_error(
                            &capture.span,
                            "value event captures must have a `Copy` type; use `copy expression as local`",
                        );
                    }
                    event_env.bind(capture.name.clone(), binding.ty.clone());
                    typed_captures.push(hir::items::UiCapture {
                        name: capture.name.clone(),
                        mode: capture.mode.clone(),
                        ty: binding.ty.clone(),
                        value: Some(TypedExpr {
                            ty: binding.ty.clone(),
                            kind: TypedExprKind::Ident(capture.name.clone()),
                            span: capture.span.clone(),
                        }),
                        span: capture.span.clone(),
                    });
                }
            }
        }
        for capture in &handler.copy_captures {
            if !names.insert(capture.name.as_str()) {
                self.emit_ui_error(&capture.span, "event capture is listed more than once");
                continue;
            }
            let mut capture_env = env.clone();
            let value = self.infer_expr(&capture.expression, &mut capture_env);
            if !self.ui_type_is_copy(&value.ty) {
                self.emit_ui_error(
                    &capture.span,
                    "`copy` event captures require a `Copy` value",
                );
            }
            event_env.bind(capture.name.clone(), value.ty.clone());
            typed_captures.push(hir::items::UiCapture {
                name: capture.name.clone(),
                mode: ast::CaptureMode::Value,
                ty: value.ty.clone(),
                value: Some(value),
                span: capture.span.clone(),
            });
        }
        let mut parameter = None;
        if let Some(param) = handler.params.first() {
            if let Some(annotation) = &param.ty {
                let annotated_ty = self.lower_ty(annotation);
                if !annotated_ty.compatible_with(&payload_ty) {
                    self.emit_mismatch(
                        &payload_ty,
                        &annotated_ty,
                        &param.span,
                        "UI event parameter",
                    );
                }
            }
            if !names.insert(param.name.as_str()) {
                self.emit_ui_error(&param.span, "event parameter conflicts with a capture");
            }
            event_env.bind(param.name.clone(), payload_ty.clone());
            parameter = Some((param.name.clone(), payload_ty));
        }
        if ui_block_has_await(&handler.body) {
            self.emit_ui_error(
                &handler.span,
                "event handlers are synchronous and cannot contain `await`",
            );
        }
        let previous_effect = self.current_effect;
        let previous_loop_depth = self.loop_depth;
        self.current_effect = ast::FunctionEffect::Effectful;
        self.loop_depth = 0;
        let body = self.check_block(&handler.body, &mut event_env);
        self.current_effect = previous_effect;
        self.loop_depth = previous_loop_depth;
        let mut returned_types = Vec::new();
        collect_ui_event_return_types(&body, &mut returned_types);
        if returned_types.is_empty() {
            returned_types.push(
                body.last()
                    .filter(|stmt| matches!(stmt.kind, TypedStmtKind::Expr(_)))
                    .map(|stmt| stmt.ty.clone())
                    .filter(|ty| matches!(ty, Ty::Result(_, _)))
                    .unwrap_or(Ty::Unit),
            );
        } else if ui_event_stmts_fall_through(&body) {
            returned_types.push(Ty::Unit);
        }
        let mut normalized_result = None;
        for inferred_result_ty in returned_types {
            let result = match inferred_result_ty {
                Ty::Unit => Some(Ty::Unit),
                Ty::Result(ok, err)
                    if (ok.as_ref() == &Ty::Unit || ok.as_ref().is_unknown())
                        && (matches!(err.as_ref(), Ty::Named(name, args) if name == "UiError" && args.is_empty())
                            || err.as_ref().is_unknown()) =>
                {
                    Some(Ty::Result(
                        Box::new(Ty::Unit),
                        Box::new(Ty::Named("UiError".into(), Vec::new())),
                    ))
                }
                _ => None,
            };
            if let Some(result) = result {
                if normalized_result
                    .as_ref()
                    .is_some_and(|existing| existing != &result)
                {
                    self.emit_ui_error(
                        &handler.span,
                        "all event handler return paths must use the same result type",
                    );
                    normalized_result = Some(Ty::Error);
                    break;
                }
                normalized_result = Some(result);
            } else {
                self.emit_ui_error(
                    &handler.span,
                    "event handlers must return `Unit` or `Result[Unit, UiError]`",
                );
                normalized_result = Some(Ty::Error);
                break;
            }
        }
        let result_ty = normalized_result.unwrap_or(Ty::Unit);
        Some(hir::items::UiEvent {
            name: handler.event.clone(),
            parameter,
            captures: typed_captures,
            body,
            result_ty,
            span: handler.span.clone(),
        })
    }

    fn ui_event_type(&self, component: &str, event: &str) -> Option<Ty> {
        let event_ty = match event {
            "tap" => "TapEvent",
            "submit" => "SubmitEvent",
            "focus_change" => "FocusEvent",
            "pointer_move" => "PointerEvent",
            "change" => {
                let value_ty = match component {
                    "check_box" | "switch" | "radio_button" | "dialog" => Ty::Bool,
                    "slider" => Ty::Float,
                    "text_field" | "text_area" | "select" => Ty::String,
                    _ => return None,
                };
                return Some(Ty::Named("ChangeEvent".into(), vec![value_ty]));
            }
            _ => return None,
        };
        Some(Ty::Named(event_ty.into(), Vec::new()))
    }

    fn ui_type_is_copy(&self, ty: &Ty) -> bool {
        ui_copy_eligible(ty, &self.ui_copy_structs)
    }

    fn emit_ui_error(&mut self, span: &Span, message: &str) {
        self.sink.emit(
            Diagnostic::error(message)
                .with_span(span.clone(), "UI DSL contract violation")
                .with_code("E0200"),
        );
    }

    fn check_block(&mut self, block: &Block, env: &mut LocalEnv) -> Vec<TypedStmt> {
        let mut stmts = Vec::new();
        for stmt in &block.stmts {
            if let Some(ts) = self.check_stmt(stmt, env) {
                stmts.push(ts);
            }
        }
        stmts
    }

    fn check_stmt(&mut self, stmt: &Stmt, env: &mut LocalEnv) -> Option<TypedStmt> {
        match stmt {
            // ── let ──────────────────────────────────────────────────────────
            Stmt::Let(ls) => {
                let declared_ty = ls.ty.as_ref().map(|annotation| self.lower_ty(annotation));
                let mut value_expr = if let Some(expected_ty) = &declared_ty {
                    self.infer_expr_with_expected(&ls.value, env, expected_ty)
                } else {
                    self.infer_expr(&ls.value, env)
                };
                let bind_ty = if let Some(ann_ty) = &declared_ty {
                    coerce_numeric_literal(&mut value_expr, &ann_ty);
                    if let (Ty::FixedArray(inner, _len), Ty::List(list_inner)) =
                        (&ann_ty, &value_expr.ty)
                    {
                        if inner.compatible_with(list_inner) {
                            value_expr.ty = ann_ty.clone();
                        }
                    }
                    if !value_expr.ty.compatible_with(&ann_ty) {
                        self.emit_mismatch(&ann_ty, &value_expr.ty, &ls.span, "let binding");
                    }
                    ann_ty.clone()
                } else {
                    value_expr.ty.clone()
                };
                env.bind(ls.name.clone(), bind_ty.clone());
                Some(TypedStmt {
                    ty: Ty::Unit,
                    kind: TypedStmtKind::Let {
                        name: ls.name.clone(),
                        ty: bind_ty,
                        value: value_expr,
                    },
                    span: ls.span.clone(),
                })
            }

            // ── var ──────────────────────────────────────────────────────────
            Stmt::Var(vs) => {
                let declared_ty = vs.ty.as_ref().map(|annotation| self.lower_ty(annotation));
                let mut value_expr = if let Some(expected_ty) = &declared_ty {
                    self.infer_expr_with_expected(&vs.value, env, expected_ty)
                } else {
                    self.infer_expr(&vs.value, env)
                };
                let bind_ty = if let Some(ann_ty) = &declared_ty {
                    coerce_numeric_literal(&mut value_expr, &ann_ty);
                    if let (Ty::FixedArray(inner, _len), Ty::List(list_inner)) =
                        (&ann_ty, &value_expr.ty)
                    {
                        if inner.compatible_with(list_inner) {
                            value_expr.ty = ann_ty.clone();
                        }
                    }
                    if !value_expr.ty.compatible_with(&ann_ty) {
                        self.emit_mismatch(&ann_ty, &value_expr.ty, &vs.span, "var binding");
                    }
                    ann_ty.clone()
                } else {
                    value_expr.ty.clone()
                };
                env.bind_mut(vs.name.clone(), bind_ty.clone());
                Some(TypedStmt {
                    ty: Ty::Unit,
                    kind: TypedStmtKind::Var {
                        name: vs.name.clone(),
                        ty: bind_ty,
                        value: value_expr,
                    },
                    span: vs.span.clone(),
                })
            }

            // ── state (UI sugar — treat like var in M0) ───────────────────
            Stmt::State(ss) => {
                let value_expr = self.infer_expr(&ss.value, env);
                let bind_ty = value_expr.ty.clone();
                env.bind_mut(ss.name.clone(), bind_ty.clone());
                Some(TypedStmt {
                    ty: Ty::Unit,
                    kind: TypedStmtKind::Var {
                        name: ss.name.clone(),
                        ty: bind_ty,
                        value: value_expr,
                    },
                    span: ss.span.clone(),
                })
            }

            // ── bare declaration `name: expr` ──────────────────────────────
            Stmt::Decl(ds) => {
                let value_expr = self.infer_expr(&ds.value, env);
                let bind_ty = value_expr.ty.clone();
                env.bind(ds.name.clone(), bind_ty.clone());
                Some(TypedStmt {
                    ty: Ty::Unit,
                    kind: TypedStmtKind::Decl {
                        name: ds.name.clone(),
                        ty: bind_ty,
                        value: value_expr,
                    },
                    span: ds.span.clone(),
                })
            }

            // ── return ───────────────────────────────────────────────────────
            Stmt::Return(rs) => {
                let expected_return = env.return_ty.clone();
                let mut typed_val = rs
                    .value
                    .as_ref()
                    .map(|expr| self.infer_expr_with_expected(expr, env, &expected_return));
                if let Some(value) = &mut typed_val {
                    coerce_numeric_literal(value, &env.return_ty);
                }
                let ret_ty = typed_val.as_ref().map_or(Ty::Unit, |e| e.ty.clone());

                if !ret_ty.compatible_with(&env.return_ty) {
                    self.emit_mismatch(&env.return_ty, &ret_ty, &rs.span, "return statement");
                }

                Some(TypedStmt {
                    ty: ret_ty,
                    kind: TypedStmtKind::Return(typed_val),
                    span: rs.span.clone(),
                })
            }

            // ── assignment ───────────────────────────────────────────────────
            Stmt::Assign(as_) => {
                self.lvalue_depth += 1;
                let target = self.infer_expr(&as_.target, env);
                self.lvalue_depth -= 1;
                if let TypedExprKind::Ident(name) = &target.kind {
                    if env.lookup(name).is_none()
                        && self.static_types.contains_key(name)
                        && !self.mutable_statics.contains(name)
                    {
                        self.sink.emit(
                            Diagnostic::error(format!(
                                "cannot assign to immutable static `{name}`"
                            ))
                            .with_span(as_.span.clone(), "declare it with `static mut`")
                            .with_code("E0200"),
                        );
                    }
                    if self.current_effect == ast::FunctionEffect::Pure
                        && self.mutable_statics.contains(name)
                    {
                        self.emit_effect_error(
                            &as_.span,
                            format!("`derive` cannot mutate shared static `{name}`"),
                        );
                    }
                }
                if self.current_effect == ast::FunctionEffect::Pure
                    && expr_contains_deref(&as_.target)
                {
                    self.emit_effect_error(
                        &as_.span,
                        "`derive` cannot mutate through a pointer".to_string(),
                    );
                }
                match &target.kind {
                    TypedExprKind::UnaryOp {
                        op: UnaryOp::Deref,
                        operand,
                    } if matches!(&operand.ty, Ty::Pointer(_, false)) => {
                        self.sink.emit(
                            Diagnostic::error("cannot assign through a `*const` pointer")
                                .with_span(as_.span.clone(), "mutable pointer required")
                                .with_code("E0200"),
                        );
                    }
                    TypedExprKind::UnaryOp {
                        op: UnaryOp::Deref,
                        operand,
                    } if matches!(&operand.ty, Ty::Reference(_, false)) => {
                        self.sink.emit(
                            Diagnostic::error("cannot assign through an immutable reference")
                                .with_span(as_.span.clone(), "use `&mut` for mutation")
                                .with_code("E0200"),
                        );
                    }
                    _ => {}
                }
                match env.mutation_root(&target) {
                    MutationRoot::Immutable(name) => {
                        self.sink.emit(
                            Diagnostic::error(format!(
                                "cannot assign to immutable binding `{name}`"
                            ))
                            .with_span(as_.span.clone(), "declare it with `var` to allow mutation")
                            .with_code("E0200"),
                        );
                    }
                    MutationRoot::Temporary => {
                        self.sink.emit(
                            Diagnostic::error("assignment target is not a mutable binding")
                                .with_span(as_.span.clone(), "expected a `var` binding")
                                .with_code("E0200"),
                        );
                    }
                    MutationRoot::Mutable | MutationRoot::External => {}
                }
                let mut value = self.infer_expr(&as_.value, env);
                let numeric_target = target.ty.is_integer() || target.ty.is_float();
                let valid_compound_target = match &as_.op {
                    ast::AssignOp::Eq => true,
                    ast::AssignOp::PlusEq => numeric_target || target.ty == Ty::String,
                    ast::AssignOp::MinusEq | ast::AssignOp::StarEq | ast::AssignOp::SlashEq => {
                        numeric_target
                    }
                    ast::AssignOp::PercentEq
                    | ast::AssignOp::AmpEq
                    | ast::AssignOp::PipeEq
                    | ast::AssignOp::CaretEq
                    | ast::AssignOp::ShlEq
                    | ast::AssignOp::ShrEq => target.ty.is_integer(),
                };
                if !valid_compound_target && !matches!(&target.ty, Ty::Unknown | Ty::Error) {
                    let (op, expected) = match &as_.op {
                        ast::AssignOp::PlusEq => ("+=", "numeric target or String"),
                        ast::AssignOp::MinusEq => ("-=", "numeric target"),
                        ast::AssignOp::StarEq => ("*=", "numeric target"),
                        ast::AssignOp::SlashEq => ("/=", "numeric target"),
                        ast::AssignOp::PercentEq => ("%=", "integer target"),
                        ast::AssignOp::AmpEq => ("&=", "integer target"),
                        ast::AssignOp::PipeEq => ("|=", "integer target"),
                        ast::AssignOp::CaretEq => ("^=", "integer target"),
                        ast::AssignOp::ShlEq => ("<<=", "integer target"),
                        ast::AssignOp::ShrEq => (">>=", "integer target"),
                        ast::AssignOp::Eq => unreachable!(),
                    };
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "compound assignment `{op}` requires a {expected}"
                        ))
                        .with_span(as_.span.clone(), "invalid compound assignment")
                        .with_code("E0200"),
                    );
                }
                coerce_numeric_literal(&mut value, &target.ty);
                if !value.ty.compatible_with(&target.ty) {
                    self.emit_mismatch(
                        &target.ty,
                        &value.ty,
                        &as_.span,
                        if as_.op == ast::AssignOp::Eq {
                            "assignment"
                        } else {
                            "compound assignment"
                        },
                    );
                }
                Some(TypedStmt {
                    ty: Ty::Unit,
                    kind: TypedStmtKind::Assign {
                        target,
                        op: as_.op.clone(),
                        value,
                    },
                    span: as_.span.clone(),
                })
            }

            // ── bare expression statement ────────────────────────────────────
            Stmt::Expr(expr) => {
                let span = expr.span();
                let typed = self.infer_expr(expr, env);
                let ty = typed.ty.clone();
                Some(TypedStmt {
                    ty,
                    kind: TypedStmtKind::Expr(typed),
                    span,
                })
            }

            // ── if ───────────────────────────────────────────────────────────
            Stmt::If(is_) => {
                let cond = self.infer_expr(&is_.condition, env);
                if !cond.ty.compatible_with(&Ty::Bool) {
                    self.emit_mismatch(&Ty::Bool, &cond.ty, &is_.span, "if condition");
                }
                let mut child_env = env.child();
                let then_body = self.check_block(&is_.then_block, &mut child_env);

                let else_body = if !is_.else_if_clauses.is_empty() || is_.else_block.is_some() {
                    let mut typed_clauses = Vec::new();
                    for (ei_cond, ei_block) in &is_.else_if_clauses {
                        let ei_cond_typed = self.infer_expr(ei_cond, env);
                        if !ei_cond_typed.ty.compatible_with(&Ty::Bool) {
                            self.emit_mismatch(
                                &Ty::Bool,
                                &ei_cond_typed.ty,
                                &is_.span,
                                "else-if condition",
                            );
                        }
                        let mut ei_env = env.child();
                        let ei_body = self.check_block(ei_block, &mut ei_env);
                        typed_clauses.push((ei_cond_typed, ei_body));
                    }
                    let mut result = if let Some(else_block) = &is_.else_block {
                        let mut else_env = env.child();
                        Some(self.check_block(else_block, &mut else_env))
                    } else {
                        None
                    };
                    for (condition, then_body) in typed_clauses.into_iter().rev() {
                        result = Some(vec![TypedStmt {
                            ty: Ty::Unit,
                            kind: TypedStmtKind::If {
                                condition,
                                then_body,
                                else_body: result,
                            },
                            span: is_.span.clone(),
                        }]);
                    }
                    result
                } else {
                    None
                };

                Some(TypedStmt {
                    ty: Ty::Unit,
                    kind: TypedStmtKind::If {
                        condition: cond,
                        then_body,
                        else_body,
                    },
                    span: is_.span.clone(),
                })
            }

            // ── while ────────────────────────────────────────────────────────
            Stmt::While(ws) => {
                let cond = self.infer_expr(&ws.condition, env);
                if !cond.ty.compatible_with(&Ty::Bool) {
                    self.emit_mismatch(&Ty::Bool, &cond.ty, &ws.span, "while condition");
                }
                let mut child = env.child();
                self.loop_depth += 1;
                let body = self.check_block(&ws.body, &mut child);
                self.loop_depth -= 1;
                Some(TypedStmt {
                    ty: Ty::Unit,
                    kind: TypedStmtKind::While {
                        condition: cond,
                        body,
                    },
                    span: ws.span.clone(),
                })
            }

            // ── loop ─────────────────────────────────────────────────────────
            Stmt::Loop(ls) => {
                let mut child = env.child();
                self.loop_depth += 1;
                let body = self.check_block(&ls.body, &mut child);
                self.loop_depth -= 1;
                Some(TypedStmt {
                    ty: Ty::Unit,
                    kind: TypedStmtKind::Loop { body },
                    span: ls.span.clone(),
                })
            }

            // ── for ──────────────────────────────────────────────────────────
            Stmt::For(fs) => {
                let iter_expr = self.infer_expr(&fs.iterable, env);
                // Infer element type from the iterable.
                let elem_ty = match &iter_expr.kind {
                    TypedExprKind::Range { .. } => Ty::Int,
                    _ => match &iter_expr.ty {
                        Ty::List(inner) => *inner.clone(),
                        _ => Ty::Unknown,
                    },
                };
                let mut child = env.child();
                child.bind(fs.binding.clone(), elem_ty);
                self.loop_depth += 1;
                let body = self.check_block(&fs.body, &mut child);
                self.loop_depth -= 1;
                Some(TypedStmt {
                    ty: Ty::Unit,
                    kind: TypedStmtKind::For {
                        binding: fs.binding.clone(),
                        iterable: iter_expr,
                        body,
                    },
                    span: fs.span.clone(),
                })
            }

            // ── match ─────────────────────────────────────────────────────────
            Stmt::Match(ms) => {
                let scrutinee = self.infer_expr(&ms.scrutinee, env);
                let arms = ms
                    .arms
                    .iter()
                    .map(|arm| self.check_match_arm(arm, &scrutinee.ty, env, false))
                    .collect();
                Some(TypedStmt {
                    ty: Ty::Unit,
                    kind: TypedStmtKind::Match { scrutinee, arms },
                    span: ms.span.clone(),
                })
            }

            Stmt::TaskGroup(block) => {
                if !self.current_async {
                    self.sink.emit(
                        Diagnostic::error("`task_group` is only valid inside an async shift")
                            .with_span(block.span.clone(), "not inside an async shift")
                            .with_code("E0214"),
                    );
                }
                let mut group_env = env.child();
                self.task_group_depth += 1;
                let body = self.check_block(block, &mut group_env);
                self.task_group_depth -= 1;
                Some(TypedStmt {
                    kind: TypedStmtKind::TaskGroup(body),
                    ty: Ty::Unit,
                    span: block.span.clone(),
                })
            }

            Stmt::Unsafe(block) => {
                self.unsafe_depth += 1;
                let body = self.check_block(block, env);
                self.unsafe_depth -= 1;
                Some(TypedStmt {
                    kind: TypedStmtKind::Unsafe(body),
                    ty: Ty::Unit,
                    span: block.span.clone(),
                })
            }

            // ── local function definition ────────────────────────────────────
            Stmt::Function(f) => {
                // Register the function's signature in fn_sigs so subsequent
                // calls within this block can resolve it, then type-check it.
                let params: Vec<Ty> = f.params.iter().map(|p| self.lower_ty(&p.ty)).collect();
                let ret = f
                    .return_ty
                    .as_ref()
                    .map(|t| self.lower_ty(t))
                    .unwrap_or(Ty::Unit);
                self.fn_sigs
                    .insert(f.name.clone(), (params.clone(), ret.clone()));
                self.fn_effects.insert(f.name.clone(), f.effect);
                if f.is_async {
                    self.async_functions.insert(f.name.clone());
                }

                // Also bind the function name in the local env.
                let fn_ty = Ty::Fn(params, Box::new(ret));
                env.bind(f.name.clone(), fn_ty);

                // Type-check the nested function (errors go to sink; we discard body).
                // `check_function` resets loop depth for the nested scope —
                // restore the outer depth afterwards so a later `break` in
                // the enclosing loop still validates.
                let outer_depth = self.loop_depth;
                let mode = if f.is_managed {
                    Mode::Managed
                } else {
                    Mode::Native
                };
                self.check_function(f.clone(), false, mode);
                self.loop_depth = outer_depth;
                None // Local fn defs don't produce a statement in the parent body.
            }

            // ── local task definition ──────────────────────────────────────
            // Phase 5/M4: checked like a Unit function and bound to an
            // opaque handle type, but the body is discarded — only
            // top-level tasks are spawnable (calling a local task fails
            // loudly at runtime: lift it to top level).
            Stmt::Task(t) => {
                env.bind(t.name.clone(), Ty::Int);
                let f = FunctionDecl {
                    name: t.name.clone(),
                    effect: ast::FunctionEffect::Effectful,
                    is_async: false,
                    generic_params: Vec::new(),
                    params: t.params.clone(),
                    return_ty: None,
                    body: FunctionBody::Block(t.body.clone()),
                    span: t.span.clone(),
                    extern_abi: None,
                    link_name: None,
                    is_c_abi_export: false,
                    is_managed: false,
                };
                let outer_depth = self.loop_depth;
                self.check_function(f, true, Mode::Native);
                self.loop_depth = outer_depth;
                None
            }

            // ── local struct definition ──────────────────────────────────────
            Stmt::Struct(s) => {
                let hir_s = self.lower_struct(s);
                self.type_defs
                    .insert(hir_s.name.clone(), TypeDef::Struct(hir_s.fields.clone()));
                None
            }

            Stmt::Defer(ds) => {
                let value = self.infer_expr(&ds.value, env);
                Some(TypedStmt {
                    ty: Ty::Unit,
                    kind: TypedStmtKind::Defer(value),
                    span: ds.span.clone(),
                })
            }

            // ── break / continue ─────────────────────────────────────────
            // Validated against `loop_depth` (a `break` inside a nested
            // `fn` is outside every loop — see `check_function`'s reset).
            // A `break` value is type-checked (errors inside it still
            // surface) but only warned about: loops are statement-position
            // with no value channel, so the value is evaluated for side
            // effects and discarded (see `TypedStmtKind::Break` docs).
            Stmt::Break(bs) => {
                if self.loop_depth == 0 {
                    self.sink.emit(
                        Diagnostic::error("`break` outside of a loop")
                            .with_span(bs.span.clone(), "here")
                            .with_code("E0205"),
                    );
                    return None;
                }
                let value = bs.value.as_ref().map(|e| self.infer_expr(e, env));
                if value.is_some() {
                    self.sink.emit(
                        Diagnostic::warning(
                            "`break` value is discarded (loops have no value channel yet)",
                        )
                        .with_span(bs.span.clone(), "here"),
                    );
                }
                Some(TypedStmt {
                    ty: Ty::Unit,
                    kind: TypedStmtKind::Break(value),
                    span: bs.span.clone(),
                })
            }
            Stmt::Continue(span) => {
                if self.loop_depth == 0 {
                    self.sink.emit(
                        Diagnostic::error("`continue` outside of a loop")
                            .with_span(span.clone(), "here")
                            .with_code("E0205"),
                    );
                    return None;
                }
                Some(TypedStmt {
                    ty: Ty::Unit,
                    kind: TypedStmtKind::Continue,
                    span: span.clone(),
                })
            }

            // ── bare field (only valid inside BareDecl body; skip in fn) ─────
            Stmt::BareField(_) => None,

            Stmt::UiEvent(handler) => {
                self.sink.emit(
                    Diagnostic::error("UI event blocks are parsed but not yet lowered")
                        .with_span(handler.span.clone(), "here")
                        .with_code("E0200"),
                );
                None
            }
            Stmt::UiFor(builder) => {
                self.sink.emit(
                    Diagnostic::error("keyed UI row builders are parsed but not yet lowered")
                        .with_span(builder.span.clone(), "here")
                        .with_code("E0200"),
                );
                None
            }
            Stmt::UiField(field) => {
                self.sink.emit(
                    Diagnostic::error(
                        "UI model fields are only valid inside a `model` declaration",
                    )
                    .with_span(field.span.clone(), "here")
                    .with_code("E0200"),
                );
                None
            }
        }
    }

    // ── Match arm ─────────────────────────────────────────────────────────────

    fn check_match_arm(
        &mut self,
        arm: &ast::MatchArm,
        scrutinee_ty: &Ty,
        env: &mut LocalEnv,
        guard_must_be_pure: bool,
    ) -> TypedArm {
        let mut arm_env = env.child();
        let pattern = self.check_pattern(&arm.pattern, scrutinee_ty, &mut arm_env);
        let guard = arm.guard.as_ref().map(|g| {
            let previous_effect = self.current_effect;
            if guard_must_be_pure {
                self.current_effect = ast::FunctionEffect::Pure;
            }
            let typed_guard = self.infer_expr(g, &mut arm_env);
            self.current_effect = previous_effect;
            // NIR.md §6: previously unchecked here, so a non-Bool guard
            // type-checked successfully and diverged at runtime (the
            // interpreter panics on a non-Bool guard value, the VM instead
            // truthiness-branches on it via `CondBranch`/`is_truthy`).
            // Same discipline as `while`'s condition check just above in
            // this file (`emit_mismatch(&Ty::Bool, &cond.ty, ...)`).
            if !typed_guard.ty.compatible_with(&Ty::Bool) {
                self.emit_mismatch(&Ty::Bool, &typed_guard.ty, &typed_guard.span, "match guard");
            }
            typed_guard
        });

        let body = match &arm.body {
            MatchBody::Block(block) => self.check_block(block, &mut arm_env),
            MatchBody::Expr(expr) => {
                let span = expr.span();
                let typed = self.infer_expr(expr, &mut arm_env);
                let ty = typed.ty.clone();
                vec![TypedStmt {
                    ty,
                    kind: TypedStmtKind::Expr(typed),
                    span,
                }]
            }
        };

        let arm_ty = body.last().map(|s| s.ty.clone()).unwrap_or(Ty::Unit);
        TypedArm {
            pattern,
            guard,
            body,
            ty: arm_ty,
            span: arm.span.clone(),
        }
    }

    fn infer_if_expr(&mut self, if_expr: &ast::IfStmt, env: &mut LocalEnv) -> TypedExpr {
        let condition = self.infer_expr(&if_expr.condition, env);
        if !matches!(condition.ty, Ty::Bool) && !matches!(condition.ty, Ty::Unknown | Ty::Error) {
            self.emit_mismatch(
                &Ty::Bool,
                &condition.ty,
                &if_expr.condition.span(),
                "if condition",
            );
        }

        let mut then_env = env.child();
        let then_body = self.check_block(&if_expr.then_block, &mut then_env);
        let then_expr = then_body
            .last()
            .filter(|stmt| matches!(stmt.kind, TypedStmtKind::Expr(_)))
            .map(|stmt| match &stmt.kind {
                TypedStmtKind::Expr(expr) => expr.clone(),
                _ => unreachable!(),
            })
            .unwrap_or(TypedExpr {
                kind: TypedExprKind::Tuple(Vec::new()),
                ty: Ty::Unit,
                span: if_expr.then_block.span.clone(),
            });

        let else_expr = if let Some(else_block) = &if_expr.else_block {
            let mut else_env = env.child();
            let else_body = self.check_block(else_block, &mut else_env);
            Some(
                else_body
                    .last()
                    .filter(|stmt| matches!(stmt.kind, TypedStmtKind::Expr(_)))
                    .map(|stmt| match &stmt.kind {
                        TypedStmtKind::Expr(expr) => expr.clone(),
                        _ => unreachable!(),
                    })
                    .unwrap_or(TypedExpr {
                        kind: TypedExprKind::Tuple(Vec::new()),
                        ty: Ty::Unit,
                        span: else_block.span.clone(),
                    }),
            )
        } else {
            None
        };

        let result_ty = else_expr
            .as_ref()
            .map(|expr| expr.ty.clone())
            .unwrap_or_else(|| then_expr.ty.clone());
        TypedExpr {
            kind: TypedExprKind::IfExpr {
                condition: Box::new(condition),
                then_expr: Box::new(then_expr),
                else_expr: else_expr.map(Box::new),
            },
            ty: result_ty,
            span: if_expr.span.clone(),
        }
    }

    fn infer_route_expr(&mut self, route: &ast::RouteExpr, env: &mut LocalEnv) -> TypedExpr {
        let scrutinee = self.infer_expr(&route.scrutinee, env);
        self.validate_route(route, &scrutinee.ty);
        let mut arms = route
            .arms
            .iter()
            .map(|arm| self.check_match_arm(arm, &scrutinee.ty, env, true))
            .collect::<Vec<_>>();

        let result_ty = arms
            .iter()
            .map(|arm| arm.ty.clone())
            .find(|ty| !matches!(ty, Ty::Unknown | Ty::Error))
            .unwrap_or(Ty::Unit);
        for arm in &mut arms {
            if let Some(last) = arm.body.last_mut() {
                if let TypedStmtKind::Expr(expr) = &mut last.kind {
                    coerce_numeric_literal(expr, &result_ty);
                    last.ty = expr.ty.clone();
                    arm.ty = expr.ty.clone();
                }
            }
            if !arm.ty.compatible_with(&result_ty) {
                self.emit_mismatch(&result_ty, &arm.ty, &arm.span, "route result");
            }
        }

        TypedExpr {
            kind: TypedExprKind::MatchExpr {
                scrutinee: Box::new(scrutinee),
                arms,
            },
            ty: result_ty,
            span: route.span.clone(),
        }
    }

    fn validate_route(&mut self, route: &ast::RouteExpr, scrutinee_ty: &Ty) {
        let mut required = match scrutinee_ty {
            Ty::Bool => Some(vec!["true".to_string(), "false".to_string()]),
            Ty::Option(_) => Some(vec!["Some".to_string(), "None".to_string()]),
            Ty::Result(_, _) => Some(vec!["Ok".to_string(), "Err".to_string()]),
            Ty::Named(name, _) => match self.type_defs.get(name) {
                Some(TypeDef::Enum(variants)) => Some(
                    variants
                        .iter()
                        .map(|(variant, _)| variant.clone())
                        .collect(),
                ),
                _ => None,
            },
            _ => None,
        };
        let mut covered = HashSet::new();
        let mut total_row_seen = false;

        for (index, arm) in route.arms.iter().enumerate() {
            if total_row_seen {
                self.sink.emit(
                    Diagnostic::error("route row is unreachable after an exhaustive row")
                        .with_span(arm.span.clone(), "unreachable route row")
                        .with_code("E0200"),
                );
            }
            if arm.is_otherwise {
                if arm.guard.is_some() {
                    self.sink.emit(
                        Diagnostic::error("`otherwise` route rows cannot have guards")
                            .with_span(arm.span.clone(), "guard is not allowed")
                            .with_code("E0200"),
                    );
                }
                if index + 1 != route.arms.len() {
                    self.sink.emit(
                        Diagnostic::error("`otherwise` must be the final route row")
                            .with_span(arm.span.clone(), "move this row to the end")
                            .with_code("E0200"),
                    );
                }
                if arm.guard.is_none() {
                    total_row_seen = true;
                    required = Some(Vec::new());
                }
                continue;
            }
            if arm.guard.is_some() {
                continue;
            }

            match &arm.pattern {
                ast::Pattern::Ident(_, _) => {
                    total_row_seen = true;
                    required = Some(Vec::new());
                }
                ast::Pattern::Wildcard(span) => {
                    self.sink.emit(
                        Diagnostic::error(
                            "use `otherwise` for a route fallback; `_` is for ignored payloads",
                        )
                        .with_span(span.clone(), "not a fallback row")
                        .with_code("E0200"),
                    );
                    total_row_seen = true;
                    required = Some(Vec::new());
                }
                ast::Pattern::Variant(name, payloads, _) => {
                    if payloads.iter().any(|pattern| {
                        !matches!(
                            pattern,
                            ast::Pattern::Ident(_, _) | ast::Pattern::Wildcard(_)
                        )
                    }) {
                        continue;
                    }
                    let Some(variant) = self.resolve_variant_name(name, scrutinee_ty) else {
                        continue;
                    };
                    if covered.insert(variant.clone()) {
                        if let Some(remaining) = required.as_mut() {
                            remaining.retain(|expected| expected != &variant);
                        }
                    } else {
                        self.sink.emit(
                            Diagnostic::error(format!("route row for `{variant}` is unreachable"))
                                .with_span(arm.span.clone(), "already covered above")
                                .with_code("E0200"),
                        );
                    }
                }
                ast::Pattern::NamedVariant(name, fields, _) => {
                    if fields.iter().any(|(_, pattern)| {
                        !matches!(
                            pattern,
                            ast::Pattern::Ident(_, _) | ast::Pattern::Wildcard(_)
                        )
                    }) {
                        continue;
                    }
                    let Some(variant) = self.resolve_variant_name(name, scrutinee_ty) else {
                        continue;
                    };
                    if covered.insert(variant.clone()) {
                        if let Some(remaining) = required.as_mut() {
                            remaining.retain(|expected| expected != &variant);
                        }
                    } else {
                        self.sink.emit(
                            Diagnostic::error(format!("route row for `{variant}` is unreachable"))
                                .with_span(arm.span.clone(), "already covered above")
                                .with_code("E0200"),
                        );
                    }
                }
                ast::Pattern::Literal(ast::Literal::Bool(value), _) => {
                    let literal = value.to_string();
                    if covered.insert(literal.clone()) {
                        if let Some(remaining) = required.as_mut() {
                            remaining.retain(|expected| expected != &literal);
                        }
                    } else {
                        self.sink.emit(
                            Diagnostic::error(format!("route row for `{literal}` is unreachable"))
                                .with_span(arm.span.clone(), "already covered above")
                                .with_code("E0200"),
                        );
                    }
                }
                _ => {}
            }
        }

        if !total_row_seen {
            if let Some(missing) = required {
                if !missing.is_empty() {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "route is not exhaustive; missing {}",
                            missing.join(", ")
                        ))
                        .with_span(
                            route.span.clone(),
                            "add the missing rows or a final `otherwise`",
                        )
                        .with_code("E0200"),
                    );
                }
            } else {
                self.sink.emit(
                    Diagnostic::error("route over this type requires a final `otherwise` row")
                        .with_span(route.span.clone(), "cannot prove this route exhaustive")
                        .with_code("E0200"),
                );
            }
        }
    }

    fn check_pattern(
        &mut self,
        pat: &ast::Pattern,
        scrutinee_ty: &Ty,
        env: &mut LocalEnv,
    ) -> TypedPattern {
        match pat {
            ast::Pattern::Wildcard(_) => TypedPattern::Wildcard,
            ast::Pattern::Ident(name, span) => {
                if self.is_enum_type(scrutinee_ty)
                    && name.chars().next().map(char::is_uppercase).unwrap_or(false)
                    && self.variant_payload_tys(name, scrutinee_ty).is_none()
                {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "unknown variant `{name}` for type `{scrutinee_ty}`"
                        ))
                        .with_span(span.clone(), "use a lowercase name to bind the whole value")
                        .with_code("E0200"),
                    );
                    TypedPattern::Wildcard
                } else {
                    // A bare identifier always binds the whole scrutinee.
                    // Enum variants must use `Variant()` / `Variant(x)` so
                    // a variant test cannot be confused with a catch-all.
                    env.bind(name.clone(), scrutinee_ty.clone());
                    TypedPattern::Ident(name.clone())
                }
            }
            ast::Pattern::Literal(lit, span) => {
                if matches!(lit, ast::Literal::Null) && !scrutinee_ty.is_raw_ptr() {
                    self.sink.emit(
                        Diagnostic::error("`null` pattern requires a raw pointer scrutinee")
                            .with_span(span.clone(), "null only matches raw pointers")
                            .with_code("E0200"),
                    );
                }
                let tl = match lit {
                    ast::Literal::Int(v) => TypedLit::Int(*v),
                    ast::Literal::Float(v) => TypedLit::Float(*v),
                    ast::Literal::Bool(v) => TypedLit::Bool(*v),
                    ast::Literal::Char(v) => TypedLit::Char(*v),
                    ast::Literal::String(v) => TypedLit::String(v.clone()),
                    ast::Literal::Null => TypedLit::Null,
                };
                TypedPattern::Literal(tl)
            }
            ast::Pattern::Variant(name, sub_pats, span) => self.check_variant_pattern(
                name,
                sub_pats.iter().map(|pattern| (None, pattern)).collect(),
                span,
                scrutinee_ty,
                env,
            ),
            ast::Pattern::NamedVariant(name, fields, span) => self.check_variant_pattern(
                name,
                fields
                    .iter()
                    .map(|(label, pattern)| (Some(label.as_str()), pattern))
                    .collect(),
                span,
                scrutinee_ty,
                env,
            ),
        }
    }

    fn check_variant_pattern(
        &mut self,
        name: &str,
        supplied: Vec<(Option<&str>, &ast::Pattern)>,
        span: &Span,
        scrutinee_ty: &Ty,
        env: &mut LocalEnv,
    ) -> TypedPattern {
        let Some(variant) = self.resolve_variant_name(name, scrutinee_ty) else {
            self.sink.emit(
                Diagnostic::error(format!(
                    "unknown variant `{name}` for type `{scrutinee_ty}`"
                ))
                .with_span(span.clone(), "variant does not belong to this type")
                .with_code("E0200"),
            );
            return TypedPattern::Wildcard;
        };
        let Some(payload_tys) = self.variant_payload_tys(&variant, scrutinee_ty) else {
            self.sink.emit(
                Diagnostic::error(format!(
                    "unknown variant `{name}` for type `{scrutinee_ty}`"
                ))
                .with_span(span.clone(), "variant does not belong to this type")
                .with_code("E0200"),
            );
            return TypedPattern::Wildcard;
        };
        let named_fields = match (scrutinee_ty, variant.as_str()) {
            (Ty::Option(_), "Some") => vec![Some("value".to_string())],
            (Ty::Result(_, _), "Ok") => vec![Some("value".to_string())],
            (Ty::Result(_, _), "Err") => vec![Some("error".to_string())],
            (Ty::Named(type_name, _), _) => self
                .enum_payload_field_names_by_qualified
                .get(&(type_name.clone(), variant.clone()))
                .cloned()
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let has_labels = supplied.iter().any(|(label, _)| label.is_some());
        let ordered_patterns = if has_labels {
            let mut ordered = vec![None; payload_tys.len()];
            for (label, pattern) in &supplied {
                let Some(label) = label else {
                    self.sink.emit(
                        Diagnostic::error(
                            "variant payload patterns cannot mix named and positional fields",
                        )
                        .with_span(
                            span.clone(),
                            "use all named fields or all positional fields",
                        )
                        .with_code("E0200"),
                    );
                    continue;
                };
                let Some(index) = named_fields
                    .iter()
                    .position(|field| field.as_deref() == Some(*label))
                else {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "variant `{name}` has no payload field named `{label}`"
                        ))
                        .with_span(span.clone(), "unknown payload field")
                        .with_code("E0200"),
                    );
                    continue;
                };
                if ordered[index].replace(*pattern).is_some() {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "payload field `{label}` is matched more than once"
                        ))
                        .with_span(span.clone(), "duplicate payload field")
                        .with_code("E0200"),
                    );
                }
            }
            if named_fields.len() != payload_tys.len() || named_fields.iter().any(Option::is_none) {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "variant `{name}` does not declare named payload fields"
                    ))
                    .with_span(span.clone(), "use positional payload patterns")
                    .with_code("E0200"),
                );
            }
            for (index, pattern) in ordered.iter().enumerate() {
                if pattern.is_none() {
                    let field_name = named_fields
                        .get(index)
                        .and_then(Option::as_deref)
                        .unwrap_or("payload");
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "variant `{name}` pattern is missing payload field `{field_name}`"
                        ))
                        .with_span(span.clone(), "missing payload field")
                        .with_code("E0200"),
                    );
                }
            }
            ordered.into_iter().collect::<Vec<_>>()
        } else {
            if payload_tys.len() != supplied.len() {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "variant `{name}` expects {} payload pattern(s), got {}",
                        payload_tys.len(),
                        supplied.len()
                    ))
                    .with_span(span.clone(), "incorrect number of payload patterns")
                    .with_code("E0200"),
                );
            }
            supplied
                .into_iter()
                .map(|(_, pattern)| Some(pattern))
                .collect::<Vec<_>>()
        };
        let typed_subs = ordered_patterns
            .iter()
            .enumerate()
            .map(|(index, pattern)| {
                let inner_ty = payload_tys.get(index).cloned().unwrap_or(Ty::Unknown);
                match pattern {
                    Some(pattern) => self.check_pattern(pattern, &inner_ty, env),
                    None => TypedPattern::Wildcard,
                }
            })
            .collect();
        TypedPattern::Variant(variant, typed_subs)
    }

    fn resolve_variant_name(&self, name: &str, scrutinee_ty: &Ty) -> Option<String> {
        let (owner, variant) = name
            .rsplit_once('.')
            .map(|(owner, variant)| (Some(owner), variant))
            .unwrap_or((None, name));
        if let Some(owner) = owner {
            let matches_owner = match scrutinee_ty {
                Ty::Option(_) => owner == "Option",
                Ty::Result(_, _) => owner == "Result",
                Ty::Named(type_name, _) => {
                    owner == type_name || owner.rsplit("::").next() == type_name.rsplit("::").next()
                }
                _ => false,
            };
            if !matches_owner {
                return None;
            }
        }
        Some(variant.to_string())
    }

    /// Return the payload types for a named enum variant, given the scrutinee
    /// type.  Used to bind pattern variables.
    fn variant_payload_tys(&self, variant_name: &str, scrutinee_ty: &Ty) -> Option<Vec<Ty>> {
        match (scrutinee_ty, variant_name) {
            (Ty::Option(inner), "Some") => return Some(vec![*inner.clone()]),
            (Ty::Option(_), "None") => return Some(Vec::new()),
            (Ty::Result(ok, _), "Ok") => return Some(vec![*ok.clone()]),
            (Ty::Result(_, err), "Err") => return Some(vec![*err.clone()]),
            _ => {}
        }

        let Ty::Named(enum_name, _) = scrutinee_ty else {
            return None;
        };
        match self.type_defs.get(enum_name) {
            Some(TypeDef::Enum(variants)) => variants
                .iter()
                .find(|(name, _)| name == variant_name)
                .map(|(_, payload_tys)| payload_tys.clone()),
            _ => None,
        }
    }

    fn is_enum_type(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Option(_) | Ty::Result(_, _) => true,
            Ty::Named(name, _) => matches!(self.type_defs.get(name), Some(TypeDef::Enum(_))),
            _ => false,
        }
    }

    // ── Expression inference ──────────────────────────────────────────────────

    fn infer_expr_with_expected(
        &mut self,
        expr: &Expr,
        env: &mut LocalEnv,
        expected: &Ty,
    ) -> TypedExpr {
        match expr {
            Expr::Call(call) => self.infer_call(call, env, Some(expected)),
            _ => self.infer_expr(expr, env),
        }
    }

    fn infer_expr(&mut self, expr: &Expr, env: &mut LocalEnv) -> TypedExpr {
        match expr {
            // ── Literals ─────────────────────────────────────────────────────
            Expr::Literal(lit, span) => self.infer_literal(lit, span),

            // ── Identifiers ──────────────────────────────────────────────────
            Expr::Ident(name, span) => {
                // Special literals.
                if name == "None" {
                    return TypedExpr {
                        ty: Ty::Option(Box::new(Ty::Unknown)),
                        kind: TypedExprKind::None,
                        span: span.clone(),
                    };
                }

                if let Some(ty) = env.lookup(name) {
                    TypedExpr {
                        ty: ty.clone(),
                        kind: TypedExprKind::Ident(name.clone()),
                        span: span.clone(),
                    }
                } else if let Some(ty) = self.const_types.get(name).cloned() {
                    TypedExpr {
                        ty,
                        kind: TypedExprKind::Ident(name.clone()),
                        span: span.clone(),
                    }
                } else if let Some(ty) = self.static_types.get(name).cloned() {
                    if self.current_effect == ast::FunctionEffect::Pure
                        && self.mutable_statics.contains(name)
                        && self.lvalue_depth == 0
                    {
                        self.emit_effect_error(
                            span,
                            format!("`derive` cannot read mutable shared static `{name}`"),
                        );
                    }
                    TypedExpr {
                        ty,
                        kind: TypedExprKind::Ident(name.clone()),
                        span: span.clone(),
                    }
                } else if let Some((params, ret)) = self.fn_sigs.get(name).cloned() {
                    let signature = Ty::Fn(params, Box::new(ret));
                    let ty = if self.c_abi_functions.contains(name) {
                        Ty::Named("CFunction".to_string(), vec![signature])
                    } else {
                        signature
                    };
                    TypedExpr {
                        ty,
                        kind: TypedExprKind::Ident(name.clone()),
                        span: span.clone(),
                    }
                } else if let Some(TypeDef::Enum(_variants)) = self.type_defs.get(name.as_str()) {
                    // This is an enum type name used as a value (not a variant)
                    TypedExpr {
                        ty: Ty::Named(name.clone(), Vec::new()),
                        kind: TypedExprKind::Ident(name.clone()),
                        span: span.clone(),
                    }
                } else if let Some((enum_name, payload_tys)) = self.enum_variants.get(name).cloned()
                {
                    // Payload-less enum variant - it's a value of the enum type
                    TypedExpr {
                        ty: Ty::Named(enum_name, payload_tys),
                        kind: TypedExprKind::Ident(name.clone()),
                        span: span.clone(),
                    }
                } else {
                    self.emit_unknown_ident(name, span, env);
                    TypedExpr {
                        ty: Ty::Error,
                        kind: TypedExprKind::Ident(name.clone()),
                        span: span.clone(),
                    }
                }
            }

            // ── Call ─────────────────────────────────────────────────────────
            Expr::Call(call) => self.infer_call(call, env, None),

            // ── Member access ─────────────────────────────────────────────────
            Expr::Member(me) => {
                if let Expr::Ident(owner, _) = me.object.as_ref() {
                    if self.ui_provider_enabled && is_ui_token_family(owner) {
                        if !ui_token_member_exists(owner, &me.field) {
                            self.emit_ui_error(
                                &me.span,
                                &format!("`{owner}` has no UI token `{}`", me.field),
                            );
                        }
                        return TypedExpr {
                            ty: Ty::Named(owner.clone(), Vec::new()),
                            kind: TypedExprKind::UiToken {
                                family: owner.clone(),
                                name: me.field.clone(),
                            },
                            span: me.span.clone(),
                        };
                    }
                    if owner == "Option" && me.field == "None" {
                        return TypedExpr {
                            ty: Ty::Option(Box::new(Ty::Unknown)),
                            kind: TypedExprKind::None,
                            span: me.span.clone(),
                        };
                    }
                    if let Some((enum_name, payload_tys)) = self
                        .enum_variants_by_qualified
                        .iter()
                        .find(|((enum_name, variant), _)| {
                            variant == &me.field
                                && (owner == enum_name
                                    || owner.rsplit("::").next() == enum_name.rsplit("::").next())
                        })
                        .map(|((enum_name, _), payload_tys)| {
                            (enum_name.clone(), payload_tys.clone())
                        })
                    {
                        return TypedExpr {
                            ty: Ty::Named(enum_name.clone(), payload_tys),
                            kind: TypedExprKind::EnumVariant {
                                enum_name,
                                variant: me.field.clone(),
                            },
                            span: me.span.clone(),
                        };
                    }
                }
                let obj = self.infer_expr(&me.object, env);
                let field_ty = self.resolve_field(&obj.ty, &me.field, &me.span);
                TypedExpr {
                    ty: field_ty,
                    kind: TypedExprKind::Member {
                        object: Box::new(obj),
                        field: me.field.clone(),
                    },
                    span: me.span.clone(),
                }
            }

            // ── Index ─────────────────────────────────────────────────────────
            Expr::Index(ie) => {
                let obj = self.infer_expr(&ie.object, env);
                let idx = self.infer_expr(&ie.index, env);
                let elem_ty = match &obj.ty {
                    Ty::List(inner) => *inner.clone(),
                    Ty::FixedArray(inner, _) => *inner.clone(),
                    Ty::String => Ty::Char,
                    Ty::Tuple(elements) => match &*ie.index {
                        Expr::Literal(Literal::Int(i), _) => usize::try_from(*i)
                            .ok()
                            .and_then(|index| elements.get(index).cloned())
                            .unwrap_or(Ty::Unknown),
                        _ => Ty::Unknown,
                    },
                    Ty::Unknown | Ty::Error => Ty::Unknown,
                    _ => Ty::Unknown,
                };
                TypedExpr {
                    ty: elem_ty,
                    kind: TypedExprKind::Index {
                        object: Box::new(obj),
                        index: Box::new(idx),
                    },
                    span: ie.span.clone(),
                }
            }

            // ── Binary ops ────────────────────────────────────────────────────
            Expr::BinOp(bo) => self.infer_binop(bo, env),

            // ── Unary ops ─────────────────────────────────────────────────────
            Expr::UnaryOp(uo) => {
                let previous_spawn_target_span = self.spawn_target_span.clone();
                self.spawn_target_span = if uo.op == UnaryOp::Spawn {
                    match &*uo.operand {
                        Expr::Call(call) => Some(call.span.clone()),
                        _ => None,
                    }
                } else {
                    None
                };
                let operand = self.infer_expr(&uo.operand, env);
                self.spawn_target_span = previous_spawn_target_span;
                let result_ty = match &uo.op {
                    UnaryOp::Neg => operand.ty.clone(),
                    UnaryOp::Not => Ty::Bool,
                    UnaryOp::BitNot => {
                        if !operand.ty.is_integer()
                            && !matches!(operand.ty, Ty::Unknown | Ty::Error)
                        {
                            self.sink.emit(
                                Diagnostic::error(format!(
                                    "bitwise `~` requires an integer, found `{}`",
                                    operand.ty
                                ))
                                .with_span(uo.span.clone(), "invalid operand")
                                .with_code("E0200"),
                            );
                        }
                        operand.ty.clone()
                    }
                    UnaryOp::AddressOf | UnaryOp::AddressOfMut => {
                        let is_local = matches!(&operand.kind, TypedExprKind::Ident(_));
                        if !is_local {
                            self.sink.emit(
                                Diagnostic::error("address-of currently requires a local variable")
                                    .with_span(uo.span.clone(), "not an addressable local")
                                    .with_code("E0200"),
                            );
                        }
                        if matches!(uo.op, UnaryOp::AddressOfMut)
                            && !matches!(&operand.kind, TypedExprKind::Ident(name) if env.is_mutable(name))
                        {
                            self.sink.emit(
                                Diagnostic::error(
                                    "`&mut` requires a mutable local declared with `var`",
                                )
                                .with_span(uo.span.clone(), "cannot mutably borrow this value")
                                .with_code("E0200"),
                            );
                        }
                        Ty::Reference(
                            Box::new(operand.ty.clone()),
                            matches!(uo.op, UnaryOp::AddressOfMut),
                        )
                    }
                    UnaryOp::RawAddressOf | UnaryOp::RawAddressOfMut => {
                        let is_local = matches!(&operand.kind, TypedExprKind::Ident(_));
                        if !is_local {
                            self.sink.emit(
                                Diagnostic::error(
                                    "raw address-of currently requires a local variable",
                                )
                                .with_span(uo.span.clone(), "not an addressable local")
                                .with_code("E0200"),
                            );
                        }
                        if self.unsafe_depth == 0 {
                            self.sink.emit(
                                Diagnostic::error(
                                    "creating a raw pointer requires an `unsafe` block",
                                )
                                .with_span(uo.span.clone(), "unsafe operation")
                                .with_code("E0206"),
                            );
                        }
                        if matches!(uo.op, UnaryOp::RawAddressOfMut)
                            && !matches!(&operand.kind, TypedExprKind::Ident(name) if env.is_mutable(name))
                        {
                            self.sink.emit(
                                Diagnostic::error(
                                    "`&raw mut` requires a mutable local declared with `var`",
                                )
                                .with_span(uo.span.clone(), "cannot create a mutable raw pointer")
                                .with_code("E0200"),
                            );
                        }
                        Ty::Pointer(
                            Box::new(operand.ty.clone()),
                            matches!(uo.op, UnaryOp::RawAddressOfMut),
                        )
                    }
                    UnaryOp::Deref => match &operand.ty {
                        Ty::Reference(inner, _) => inner.as_ref().clone(),
                        Ty::Pointer(inner, _) => {
                            if self.unsafe_depth == 0 {
                                self.sink.emit(
                                    Diagnostic::error(
                                        "dereferencing a raw pointer requires an `unsafe` block",
                                    )
                                    .with_span(uo.span.clone(), "unsafe operation")
                                    .with_code("E0206"),
                                );
                            }
                            inner.as_ref().clone()
                        }
                        Ty::Named(name, args) if name == "Ptr" && args.len() == 1 => {
                            if self.unsafe_depth == 0 {
                                self.sink.emit(
                                    Diagnostic::error(
                                        "dereferencing a raw pointer requires an `unsafe` block",
                                    )
                                    .with_span(uo.span.clone(), "unsafe operation")
                                    .with_code("E0206"),
                                );
                            }
                            args[0].clone()
                        }
                        _ => {
                            self.sink.emit(
                                Diagnostic::error(format!(
                                    "cannot dereference non-reference type `{}`",
                                    operand.ty
                                ))
                                .with_span(uo.span.clone(), "expected a reference or raw pointer")
                                .with_code("E0200"),
                            );
                            Ty::Error
                        }
                    },
                    UnaryOp::Spawn => {
                        if self.task_group_depth == 0 {
                            self.sink.emit(
                                Diagnostic::error(
                                    "`spawn` is only valid inside `task_group` in an async shift",
                                )
                                .with_span(uo.span.clone(), "outside an async task scope")
                                .with_code("E0214"),
                            );
                        }
                        if !matches!(&*uo.operand, Expr::Call(_)) {
                            self.sink.emit(
                                Diagnostic::error("`spawn` requires a function call")
                                    .with_span(uo.span.clone(), "expected `spawn function(...)`")
                                    .with_code("E0200"),
                            );
                        }
                        let target_is_async = match &*uo.operand {
                            Expr::Call(call) => match call.callee.as_ref() {
                                Expr::Ident(name, _) => self.async_functions.contains(name),
                                _ => false,
                            },
                            _ => false,
                        };
                        if !target_is_async {
                            self.sink.emit(
                                Diagnostic::error("`spawn` must call an async shift")
                                    .with_span(uo.span.clone(), "target is not async")
                                    .with_code("E0214"),
                            );
                        }
                        Ty::TaskHandle(Box::new(operand.ty.clone()))
                    }
                    UnaryOp::Await => {
                        if !self.await_allowed {
                            self.sink.emit(
                                Diagnostic::error("`await` is only valid in async execution")
                                    .with_span(uo.span.clone(), "not inside an async shift")
                                    .with_code("E0213"),
                            );
                        }
                        match &operand.ty {
                            Ty::TaskHandle(result) => result.as_ref().clone(),
                            Ty::Unknown | Ty::Error => Ty::Unknown,
                            other if self.current_async => {
                                self.sink.emit(
                                    Diagnostic::error(format!(
                                        "`await` requires a task handle, found `{other}`"
                                    ))
                                    .with_span(uo.span.clone(), "invalid await operand")
                                    .with_code("E0200"),
                                );
                                Ty::Error
                            }
                            _ => Ty::Unknown,
                        }
                    }
                };
                TypedExpr {
                    ty: result_ty,
                    kind: TypedExprKind::UnaryOp {
                        op: uo.op.clone(),
                        operand: Box::new(operand),
                    },
                    span: uo.span.clone(),
                }
            }

            Expr::Cast(cast) => {
                let expression = self.infer_expr(&cast.expression, env);
                let target = self.lower_ty(&cast.target);
                let pointer_cast = matches!(&expression.ty, Ty::Pointer(_, _))
                    || matches!(&target, Ty::Pointer(_, _));
                let compatible_pointer_cast = match (&expression.ty, &target) {
                    (Ty::Pointer(_, source_mut), Ty::Pointer(_, target_mut)) => {
                        !*target_mut || *source_mut
                    }
                    _ => false,
                };
                let valid = match (&expression.ty, &target) {
                    (Ty::Pointer(_, _), Ty::Pointer(_, _)) => compatible_pointer_cast,
                    (Ty::Pointer(_, _), ty) if ty.is_integer() => true,
                    (ty, Ty::Pointer(_, _)) if ty.is_integer() => true,
                    (source, target)
                        if (source.is_integer() || source.is_float())
                            && (target.is_integer() || target.is_float()) =>
                    {
                        true
                    }
                    (Ty::Char, target) if target.is_integer() => true,
                    (source, Ty::Char) if source.is_integer() => true,
                    _ => false,
                };
                if !valid {
                    self.sink.emit(
                        Diagnostic::error(format!("cannot cast `{}` to `{target}`", expression.ty))
                            .with_span(cast.span.clone(), "unsupported cast")
                            .with_code("E0200"),
                    );
                }
                if pointer_cast && self.unsafe_depth == 0 {
                    self.sink.emit(
                        Diagnostic::error("raw pointer casts require an `unsafe` block")
                            .with_span(cast.span.clone(), "unsafe operation")
                            .with_code("E0206"),
                    );
                }
                TypedExpr {
                    ty: target,
                    kind: TypedExprKind::Cast(Box::new(expression)),
                    span: cast.span.clone(),
                }
            }

            // ── Try (`?`) ─────────────────────────────────────────────────────
            Expr::Try(te) => {
                let inner = self.infer_expr(&te.expr, env);
                if let Some(unwrapped) = inner.ty.unwrap_fallible() {
                    TypedExpr {
                        ty: unwrapped,
                        kind: TypedExprKind::Try(Box::new(inner)),
                        span: te.span.clone(),
                    }
                } else if inner.ty.is_error() || inner.ty.is_unknown() {
                    TypedExpr {
                        ty: Ty::Unknown,
                        kind: TypedExprKind::Try(Box::new(inner)),
                        span: te.span.clone(),
                    }
                } else {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "`?` applied to non-Result/Option type `{}`",
                            inner.ty
                        ))
                        .with_span(te.span.clone(), "here")
                        .with_code("E0203"),
                    );
                    TypedExpr {
                        ty: Ty::Error,
                        kind: TypedExprKind::Try(Box::new(inner)),
                        span: te.span.clone(),
                    }
                }
            }

            // ── String interpolation ──────────────────────────────────────────
            Expr::StringInterp(si) => {
                let parts: Vec<TypedInterpPart> = si
                    .parts
                    .iter()
                    .map(|p| match p {
                        InterpPart::Literal(s) => TypedInterpPart::Literal(s.clone()),
                        InterpPart::Expr(e) => TypedInterpPart::Expr(self.infer_expr(e, env)),
                    })
                    .collect();
                TypedExpr {
                    ty: Ty::String,
                    kind: TypedExprKind::StringInterp(parts),
                    span: si.span.clone(),
                }
            }

            // ── Range ─────────────────────────────────────────────────────────
            Expr::Range(re) => {
                let start = self.infer_expr(&re.start, env);
                let end = self.infer_expr(&re.end, env);
                for (bound, label) in [(&start, "range start"), (&end, "range end")] {
                    if !matches!(bound.ty, Ty::Int | Ty::Unknown | Ty::Error) {
                        self.sink.emit(
                            Diagnostic::error(format!("{label} must be Int, found `{}`", bound.ty))
                                .with_span(bound.span.clone(), "expected Int")
                                .with_code("E0200"),
                        );
                    }
                }
                TypedExpr {
                    ty: Ty::Unknown, // Range type not specified in M0.
                    kind: TypedExprKind::Range {
                        start: Box::new(start),
                        end: Box::new(end),
                        inclusive: re.inclusive,
                    },
                    span: re.span.clone(),
                }
            }

            // ── Struct literal: `User { id: 1, name: "Alice" }` ───────────────
            Expr::StructLit(sl) => {
                let expected_fields = match self.type_defs.get(sl.name.as_str()) {
                    Some(TypeDef::Struct(fields)) => Some(fields.clone()),
                    _ => None,
                };
                let mut fields = Vec::new();
                for field in &sl.fields {
                    match field {
                        StructField::Named(name, value) => {
                            let mut value = self.infer_expr(value, env);
                            if let Some((_, expected)) = expected_fields
                                .as_ref()
                                .and_then(|fields| fields.iter().find(|(field, _)| field == name))
                            {
                                coerce_numeric_literal(&mut value, expected);
                            }
                            fields.push((name.clone(), value));
                        }
                        StructField::Spread(_) => {
                            // Spread in struct literal - type checking would need
                            // to verify the spread expression is a compatible struct
                            // For M0, we just skip spread in field list
                        }
                    }
                }
                TypedExpr {
                    ty: Ty::Named(sl.name.clone(), vec![]),
                    kind: TypedExprKind::StructLit {
                        name: sl.name.clone(),
                        fields,
                    },
                    span: sl.span.clone(),
                }
            }

            // ── Spread expression: `...expr` ────────────────────────────────
            Expr::Spread(spread) => {
                let expr = self.infer_expr(&spread.expr, env);
                let span = spread.span.clone();
                // Spread propagates the inner expression's type
                TypedExpr {
                    ty: expr.ty.clone(),
                    kind: TypedExprKind::Spread(Box::new(expr)),
                    span,
                }
            }

            // ── List literal: `[a, b, c]` ──────────────────────────────────
            Expr::ListLit(ll) => {
                let elements: Vec<TypedExpr> = ll
                    .elements
                    .iter()
                    .map(|e| self.infer_expr(e, env))
                    .collect();
                // Infer element type from the first element, or Unknown if empty.
                let elem_ty = elements
                    .first()
                    .map(|e| e.ty.clone())
                    .unwrap_or(Ty::Unknown);
                TypedExpr {
                    ty: Ty::List(Box::new(elem_ty)),
                    kind: TypedExprKind::List(elements),
                    span: ll.span.clone(),
                }
            }

            Expr::Tuple(elements, span) => {
                let values: Vec<TypedExpr> = elements
                    .iter()
                    .map(|element| self.infer_expr(element, env))
                    .collect();
                let ty = Ty::Tuple(values.iter().map(|value| value.ty.clone()).collect());
                TypedExpr {
                    ty,
                    kind: TypedExprKind::Tuple(values),
                    span: span.clone(),
                }
            }

            // ── Closure: `|params| body` ─────────────────────────────────────
            Expr::Closure(cl) => {
                let mut closure_env = if cl.legacy_implicit_captures {
                    env.child()
                } else {
                    LocalEnv::new(&[], &Ty::Unit)
                };
                for (name, ty) in &self.const_types {
                    closure_env.bind(name.clone(), ty.clone());
                }
                let mut captures = Vec::with_capacity(cl.captures.len());
                let mut seen_captures = HashSet::new();
                for capture in &cl.captures {
                    if !seen_captures.insert(capture.name.as_str()) {
                        self.sink.emit(
                            Diagnostic::error(format!(
                                "closure captures `{}` more than once",
                                capture.name
                            ))
                            .with_span(capture.span.clone(), "duplicate capture")
                            .with_code("E0200"),
                        );
                        continue;
                    }
                    let Some(binding) = env.lookup_binding(&capture.name) else {
                        self.emit_unknown_ident(&capture.name, &capture.span, env);
                        continue;
                    };
                    let source_ty = binding.ty.clone();
                    if capture.mode == ast::CaptureMode::Mutable && !binding.mutable {
                        self.sink.emit(
                            Diagnostic::error(format!(
                                "mutable capture `{}` requires a mutable binding",
                                capture.name
                            ))
                            .with_span(capture.span.clone(), "declare the binding with `var`")
                            .with_code("E0200"),
                        );
                    }
                    let capture_ty = match capture.mode {
                        ast::CaptureMode::Value => source_ty.clone(),
                        ast::CaptureMode::Shared => match &source_ty {
                            Ty::Reference(inner, _) => Ty::Reference(inner.clone(), false),
                            other => Ty::Reference(Box::new(other.clone()), false),
                        },
                        ast::CaptureMode::Mutable => {
                            Ty::Reference(Box::new(source_ty.clone()), true)
                        }
                    };
                    closure_env.bind(capture.name.clone(), capture_ty.clone());
                    captures.push(hir::items::TypedCapture {
                        name: capture.name.clone(),
                        mode: capture.mode,
                        source_ty,
                        ty: capture_ty,
                        span: capture.span.clone(),
                    });
                }
                let mut param_tys = Vec::with_capacity(cl.params.len());
                for (index, param) in cl.params.iter().enumerate() {
                    let ty = cl
                        .param_types
                        .get(index)
                        .and_then(|annotation| annotation.as_ref())
                        .map(|annotation| self.lower_ty(annotation))
                        .unwrap_or(Ty::Unknown);
                    if cl.param_mutability.get(index).copied().unwrap_or(false) {
                        closure_env.bind_mut(param.clone(), ty.clone());
                    } else {
                        closure_env.bind(param.clone(), ty.clone());
                    }
                    param_tys.push(ty);
                }
                let previous_await_allowed = self.await_allowed;
                let previous_async = self.current_async;
                let previous_task_group_depth = self.task_group_depth;
                if self.current_effect != ast::FunctionEffect::Unspecified {
                    self.await_allowed = false;
                }
                self.current_async = false;
                self.task_group_depth = 0;
                let body_expr = self.infer_expr(&cl.body, &mut closure_env);
                self.await_allowed = previous_await_allowed;
                self.current_async = previous_async;
                self.task_group_depth = previous_task_group_depth;
                let return_ty = body_expr.ty.clone();
                let fn_ty = Ty::Fn(param_tys, Box::new(return_ty));
                TypedExpr {
                    ty: fn_ty.clone(),
                    kind: TypedExprKind::Closure {
                        params: cl.params.clone(),
                        captures,
                        legacy_implicit_captures: cl.legacy_implicit_captures,
                        body: Box::new(body_expr),
                    },
                    span: cl.span.clone(),
                }
            }

            Expr::Route(route) => self.infer_route_expr(route, env),
            Expr::If(if_expr) => self.infer_if_expr(if_expr.as_ref(), env),
        }
    }

    fn infer_literal(&self, lit: &ast::Literal, span: &Span) -> TypedExpr {
        match lit {
            ast::Literal::Int(v) => TypedExpr {
                ty: Ty::Int,
                kind: TypedExprKind::IntLit(*v),
                span: span.clone(),
            },
            ast::Literal::Float(v) => TypedExpr {
                ty: Ty::Float,
                kind: TypedExprKind::FloatLit(*v),
                span: span.clone(),
            },
            ast::Literal::Bool(v) => TypedExpr {
                ty: Ty::Bool,
                kind: TypedExprKind::BoolLit(*v),
                span: span.clone(),
            },
            ast::Literal::Char(v) => TypedExpr {
                ty: Ty::Char,
                kind: TypedExprKind::CharLit(*v),
                span: span.clone(),
            },
            ast::Literal::String(v) => TypedExpr {
                ty: Ty::String,
                kind: TypedExprKind::StringLit(v.clone()),
                span: span.clone(),
            },
            ast::Literal::Null => TypedExpr {
                ty: Ty::Pointer(Box::new(Ty::Unknown), false),
                kind: TypedExprKind::Null,
                span: span.clone(),
            },
        }
    }

    // ── Call inference ────────────────────────────────────────────────────────

    fn bind_generic_type(bindings: &mut HashMap<String, Ty>, expected: &Ty, actual: &Ty) {
        match (expected, actual) {
            (Ty::Named(name, args), actual)
                if args.is_empty() && !matches!(actual, Ty::Unknown | Ty::Error) =>
            {
                bindings
                    .entry(name.clone())
                    .or_insert_with(|| actual.clone());
            }
            (Ty::List(expected), Ty::List(actual)) | (Ty::Option(expected), Ty::Option(actual)) => {
                Self::bind_generic_type(bindings, expected, actual);
            }
            (Ty::FixedArray(expected, _), Ty::FixedArray(actual, _)) => {
                Self::bind_generic_type(bindings, expected, actual);
            }
            (Ty::Pointer(expected, expected_mut), Ty::Pointer(actual, _)) if *expected_mut => {
                Self::bind_generic_type(bindings, expected, actual);
            }
            (Ty::Pointer(expected, _), Ty::Pointer(actual, _)) => {
                Self::bind_generic_type(bindings, expected, actual);
            }
            (Ty::Reference(expected, expected_mut), Ty::Reference(actual, actual_mut))
                if !*expected_mut || *actual_mut =>
            {
                Self::bind_generic_type(bindings, expected, actual);
            }
            (Ty::Tuple(expected), Ty::Tuple(actual)) => {
                for (expected, actual) in expected.iter().zip(actual) {
                    Self::bind_generic_type(bindings, expected, actual);
                }
            }
            (Ty::Fn(expected_params, expected_ret), Ty::Fn(actual_params, actual_ret)) => {
                for (expected, actual) in expected_params.iter().zip(actual_params) {
                    Self::bind_generic_type(bindings, expected, actual);
                }
                Self::bind_generic_type(bindings, expected_ret, actual_ret);
            }
            _ => {}
        }
    }

    fn bind_declared_generic_type(
        bindings: &mut HashMap<String, Ty>,
        generic_names: &HashSet<String>,
        expected: &Ty,
        actual: &Ty,
    ) {
        match (expected, actual) {
            (Ty::Named(name, args), actual)
                if args.is_empty()
                    && generic_names.contains(name)
                    && !matches!(actual, Ty::Unknown | Ty::Error) =>
            {
                bindings
                    .entry(name.clone())
                    .or_insert_with(|| actual.clone());
            }
            (Ty::Named(expected_name, expected_args), Ty::Named(actual_name, actual_args))
                if expected_name == actual_name =>
            {
                for (expected, actual) in expected_args.iter().zip(actual_args) {
                    Self::bind_declared_generic_type(bindings, generic_names, expected, actual);
                }
            }
            (Ty::List(expected), Ty::List(actual))
            | (Ty::Option(expected), Ty::Option(actual))
            | (Ty::TaskHandle(expected), Ty::TaskHandle(actual)) => {
                Self::bind_declared_generic_type(bindings, generic_names, expected, actual);
            }
            (Ty::FixedArray(expected, _), Ty::FixedArray(actual, _))
            | (Ty::Pointer(expected, _), Ty::Pointer(actual, _))
            | (Ty::Reference(expected, _), Ty::Reference(actual, _)) => {
                Self::bind_declared_generic_type(bindings, generic_names, expected, actual);
            }
            (Ty::Result(expected_ok, expected_err), Ty::Result(actual_ok, actual_err)) => {
                Self::bind_declared_generic_type(bindings, generic_names, expected_ok, actual_ok);
                Self::bind_declared_generic_type(bindings, generic_names, expected_err, actual_err);
            }
            (Ty::Tuple(expected), Ty::Tuple(actual)) => {
                for (expected, actual) in expected.iter().zip(actual) {
                    Self::bind_declared_generic_type(bindings, generic_names, expected, actual);
                }
            }
            (Ty::Fn(expected_params, expected_ret), Ty::Fn(actual_params, actual_ret)) => {
                for (expected, actual) in expected_params.iter().zip(actual_params) {
                    Self::bind_declared_generic_type(bindings, generic_names, expected, actual);
                }
                Self::bind_declared_generic_type(bindings, generic_names, expected_ret, actual_ret);
            }
            _ => {}
        }
    }

    fn type_implements_trait(&self, trait_name: &str, ty: &Ty) -> bool {
        if builtin_type_implements_trait(trait_name, ty)
            || self
                .trait_impls
                .iter()
                .any(|(implemented_trait, implemented_ty)| {
                    implemented_trait == trait_name && implemented_ty == ty
                })
        {
            return true;
        }
        if let Ty::Named(name, args) = ty {
            if args.is_empty() {
                return self.current_generic_params.iter().any(|param| {
                    param.name == *name && param.bounds.iter().any(|bound| bound == trait_name)
                });
            }
        }
        false
    }

    fn request_specialization(
        &mut self,
        function_name: &str,
        generic_params: &[ast::GenericParam],
        bindings: &HashMap<String, Ty>,
        call_span: &Span,
    ) -> Option<String> {
        if self.builtin_generic_functions.contains(function_name) {
            return Some(function_name.to_string());
        }
        let mut generic_names = generic_params
            .iter()
            .map(|param| param.name.clone())
            .collect::<HashSet<_>>();
        generic_names.extend(
            self.current_generic_params
                .iter()
                .map(|param| param.name.clone()),
        );
        let type_args = generic_params
            .iter()
            .map(|param| bindings.get(&param.name).cloned())
            .collect::<Option<Vec<_>>>()?;
        if type_args
            .iter()
            .any(|ty| type_contains_generic(ty, &generic_names))
        {
            return None;
        }

        let key = (function_name.to_string(), type_args.clone());
        if let Some(specialized_name) = self.specialized_functions.get(&key) {
            return Some(specialized_name.clone());
        }
        if self.specialized_functions.len() >= MAX_GENERIC_SPECIALIZATIONS {
            self.sink.emit(
                Diagnostic::error(format!(
                    "generic specialization limit ({MAX_GENERIC_SPECIALIZATIONS}) exceeded"
                ))
                .with_span(call_span.clone(), "specialization limit reached")
                .with_code("E0308"),
            );
            return None;
        }
        let specialized_name = loop {
            let candidate = format!(
                "__noct_specialized_{}_{}",
                function_name, self.next_specialization_id
            );
            self.next_specialization_id += 1;
            if !self.fn_sigs.contains_key(&candidate) {
                break candidate;
            }
        };
        let substitutions = generic_params
            .iter()
            .zip(type_args)
            .map(|(param, ty)| (param.name.clone(), ty))
            .collect::<HashMap<_, _>>();
        self.specialized_functions
            .insert(key, specialized_name.clone());
        self.specialization_requests.push((
            function_name.to_string(),
            substitutions,
            specialized_name.clone(),
            call_span.clone(),
        ));
        Some(specialized_name)
    }

    fn substitute_generic_type(ty: &Ty, bindings: &HashMap<String, Ty>) -> Ty {
        match ty {
            Ty::Named(name, args) if args.is_empty() => {
                bindings.get(name).cloned().unwrap_or_else(|| ty.clone())
            }
            Ty::Named(name, args) => Ty::Named(
                name.clone(),
                args.iter()
                    .map(|arg| Self::substitute_generic_type(arg, bindings))
                    .collect(),
            ),
            Ty::List(inner) => Ty::List(Box::new(Self::substitute_generic_type(inner, bindings))),
            Ty::FixedArray(inner, len) => Ty::FixedArray(
                Box::new(Self::substitute_generic_type(inner, bindings)),
                *len,
            ),
            Ty::Option(inner) => {
                Ty::Option(Box::new(Self::substitute_generic_type(inner, bindings)))
            }
            Ty::Result(ok, err) => Ty::Result(
                Box::new(Self::substitute_generic_type(ok, bindings)),
                Box::new(Self::substitute_generic_type(err, bindings)),
            ),
            Ty::Pointer(inner, mutable) => Ty::Pointer(
                Box::new(Self::substitute_generic_type(inner, bindings)),
                *mutable,
            ),
            Ty::Reference(inner, mutable) => Ty::Reference(
                Box::new(Self::substitute_generic_type(inner, bindings)),
                *mutable,
            ),
            Ty::Tuple(items) => Ty::Tuple(
                items
                    .iter()
                    .map(|item| Self::substitute_generic_type(item, bindings))
                    .collect(),
            ),
            Ty::Fn(params, ret) => Ty::Fn(
                params
                    .iter()
                    .map(|param| Self::substitute_generic_type(param, bindings))
                    .collect(),
                Box::new(Self::substitute_generic_type(ret, bindings)),
            ),
            other => other.clone(),
        }
    }

    fn infer_enum_constructor_call(
        &mut self,
        call: &ast::CallExpr,
        env: &mut LocalEnv,
    ) -> Option<TypedExpr> {
        let (owner, variant, payload_tys) = match call.callee.as_ref() {
            Expr::Ident(variant, _) => {
                if call.args.is_empty() {
                    if let Some((owner, payload_tys)) = self.enum_variants.get(variant) {
                        return Some(TypedExpr {
                            ty: Ty::Named(owner.clone(), payload_tys.clone()),
                            kind: TypedExprKind::EnumConstruct {
                                enum_name: owner.clone(),
                                variant: variant.clone(),
                                payloads: Vec::new(),
                            },
                            span: call.span.clone(),
                        });
                    }
                }
                let (owner, payload_tys) = self.enum_payload_variants.get(variant)?;
                (owner.clone(), variant.clone(), payload_tys.clone())
            }
            Expr::Member(member) => {
                let Expr::Ident(owner, _) = member.object.as_ref() else {
                    return None;
                };
                if call.args.is_empty() {
                    if let Some((enum_name, payload_tys)) = self
                        .enum_variants_by_qualified
                        .iter()
                        .find(|((enum_name, variant), _)| {
                            variant == &member.field
                                && (owner == enum_name
                                    || owner.rsplit("::").next() == enum_name.rsplit("::").next())
                        })
                        .map(|((enum_name, _), payload_tys)| {
                            (enum_name.clone(), payload_tys.clone())
                        })
                    {
                        return Some(TypedExpr {
                            ty: Ty::Named(enum_name.clone(), payload_tys),
                            kind: TypedExprKind::EnumConstruct {
                                enum_name,
                                variant: member.field.clone(),
                                payloads: Vec::new(),
                            },
                            span: call.span.clone(),
                        });
                    }
                }
                let (key, payload_tys) = self.enum_payload_variants_by_qualified.iter().find(
                    |((enum_name, variant), _)| {
                        variant == &member.field
                            && (owner == enum_name
                                || owner.rsplit("::").next() == enum_name.rsplit("::").next())
                    },
                )?;
                (key.0.clone(), member.field.clone(), payload_tys.clone())
            }
            _ => return None,
        };
        let field_names = self
            .enum_payload_field_names_by_qualified
            .get(&(owner.clone(), variant.clone()))
            .cloned()
            .unwrap_or_default();
        let has_labels = call.args.iter().any(|arg| arg.label.is_some());
        let mut payloads: Vec<Option<TypedExpr>> = vec![None; payload_tys.len()];

        if has_labels {
            if field_names.len() != payload_tys.len() || field_names.iter().any(Option::is_none) {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "variant `{variant}` does not declare named payload fields"
                    ))
                    .with_span(call.span.clone(), "use positional payload arguments")
                    .with_code("E0200"),
                );
            }
            for arg in &call.args {
                let value = self.infer_expr(&arg.value, env);
                let Some(label) = arg.label.as_deref() else {
                    self.sink.emit(
                        Diagnostic::error(
                            "enum constructor arguments cannot mix named and positional fields",
                        )
                        .with_span(
                            arg.span.clone(),
                            "use all named fields or all positional fields",
                        )
                        .with_code("E0200"),
                    );
                    continue;
                };
                let Some(index) = field_names
                    .iter()
                    .position(|field| field.as_deref() == Some(label))
                else {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "variant `{variant}` has no payload field named `{label}`"
                        ))
                        .with_span(arg.span.clone(), "unknown payload field")
                        .with_code("E0200"),
                    );
                    continue;
                };
                if payloads[index].is_some() {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "payload field `{label}` is supplied more than once"
                        ))
                        .with_span(arg.span.clone(), "duplicate payload field")
                        .with_code("E0200"),
                    );
                    continue;
                }
                payloads[index] = Some(value);
            }
            for (index, payload) in payloads.iter().enumerate() {
                if payload.is_none() {
                    let field_name = field_names
                        .get(index)
                        .and_then(Option::as_deref)
                        .unwrap_or("payload");
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "constructor `{variant}` is missing payload field `{field_name}`"
                        ))
                        .with_span(call.span.clone(), "missing payload field")
                        .with_code("E0200"),
                    );
                }
            }
        } else {
            if call.args.len() != payload_tys.len() {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "expected {} enum payload value(s), found {}",
                        payload_tys.len(),
                        call.args.len()
                    ))
                    .with_span(call.span.clone(), "incorrect enum payload arity")
                    .with_code("E0200"),
                );
            }
            for (index, arg) in call.args.iter().enumerate() {
                if index < payloads.len() {
                    payloads[index] = Some(self.infer_expr(&arg.value, env));
                } else {
                    self.infer_expr(&arg.value, env);
                }
            }
        }

        let mut typed_payloads = Vec::with_capacity(payload_tys.len());
        for (index, (payload, expected)) in payloads.into_iter().zip(&payload_tys).enumerate() {
            let mut payload = payload.unwrap_or_else(|| TypedExpr {
                ty: Ty::Error,
                kind: TypedExprKind::Ident("_".into()),
                span: call.span.clone(),
            });
            coerce_numeric_literal(&mut payload, expected);
            if !payload.ty.compatible_with(expected) {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "enum payload {} type mismatch: expected `{expected}`, found `{}`",
                        index + 1,
                        payload.ty
                    ))
                    .with_span(payload.span.clone(), "payload type mismatch")
                    .with_code("E0200"),
                );
            }
            typed_payloads.push(payload);
        }
        Some(TypedExpr {
            ty: Ty::Named(owner.clone(), Vec::new()),
            kind: TypedExprKind::EnumConstruct {
                enum_name: owner,
                variant,
                payloads: typed_payloads,
            },
            span: call.span.clone(),
        })
    }

    fn infer_builtin_constructor_argument(
        &mut self,
        call: &ast::CallExpr,
        expected_label: &str,
        env: &mut LocalEnv,
    ) -> TypedExpr {
        if call.args.len() != 1 {
            self.sink.emit(
                Diagnostic::error(format!(
                    "constructor expects exactly one payload value, found {}",
                    call.args.len()
                ))
                .with_span(call.span.clone(), "incorrect payload arity")
                .with_code("E0200"),
            );
        }
        for extra in call.args.iter().skip(1) {
            self.infer_expr(&extra.value, env);
        }
        if let Some(arg) = call.args.first() {
            if let Some(label) = &arg.label {
                if label != expected_label {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "constructor payload field is `{expected_label}`, not `{label}`"
                        ))
                        .with_span(arg.span.clone(), "incorrect payload field")
                        .with_code("E0200"),
                    );
                }
            }
            self.infer_expr(&arg.value, env)
        } else {
            TypedExpr {
                ty: Ty::Error,
                kind: TypedExprKind::Ident("_".into()),
                span: call.span.clone(),
            }
        }
    }

    fn infer_archetype_constructor_call(
        &mut self,
        call: &ast::CallExpr,
        env: &mut LocalEnv,
    ) -> Option<TypedExpr> {
        let Expr::Ident(name, _) = call.callee.as_ref() else {
            return None;
        };
        let (resolved_name, fields) = match self.type_defs.get(name.as_str()) {
            Some(TypeDef::Struct(fields)) => (name.clone(), fields.clone()),
            _ => return None,
        };
        let mut values: Vec<(String, Option<TypedExpr>)> = fields
            .iter()
            .map(|(field, _)| (field.clone(), None))
            .collect();
        let has_labels = call.args.iter().any(|arg| arg.label.is_some());

        if has_labels {
            for arg in &call.args {
                let Some(label) = arg.label.as_deref() else {
                    self.sink.emit(
                        Diagnostic::error(
                            "archetype constructor arguments cannot mix named and positional fields",
                        )
                        .with_span(arg.span.clone(), "use all named fields")
                        .with_code("E0200"),
                    );
                    continue;
                };
                let Some((_, slot)) = values.iter_mut().find(|(field, _)| field == label) else {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "archetype `{name}` has no field named `{label}`"
                        ))
                        .with_span(arg.span.clone(), "unknown field")
                        .with_code("E0200"),
                    );
                    continue;
                };
                if slot.is_some() {
                    self.sink.emit(
                        Diagnostic::error(format!("field `{label}` is supplied more than once"))
                            .with_span(arg.span.clone(), "duplicate field")
                            .with_code("E0200"),
                    );
                    continue;
                }
                let mut value = self.infer_expr(&arg.value, env);
                if let Some((_, expected)) = fields.iter().find(|(field, _)| field == label) {
                    coerce_numeric_literal(&mut value, expected);
                }
                *slot = Some(value);
            }
        } else {
            if call.args.len() != fields.len() {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "expected {} archetype field value(s), found {}",
                        fields.len(),
                        call.args.len()
                    ))
                    .with_span(call.span.clone(), "wrong field count")
                    .with_code("E0200"),
                );
            }
            for (index, arg) in call.args.iter().enumerate() {
                let Some((field, slot)) = values.get_mut(index) else {
                    break;
                };
                let mut value = self.infer_expr(&arg.value, env);
                if let Some((_, expected)) = fields.iter().find(|(name, _)| name == field) {
                    coerce_numeric_literal(&mut value, expected);
                }
                *slot = Some(value);
            }
        }

        let mut missing = false;
        let typed_fields = values
            .into_iter()
            .filter_map(|(field, value)| {
                if let Some(value) = value {
                    Some((field, value))
                } else {
                    missing = true;
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "archetype constructor `{name}` is missing field `{field}`"
                        ))
                        .with_span(call.span.clone(), "missing field")
                        .with_code("E0200"),
                    );
                    None
                }
            })
            .collect::<Vec<_>>();

        if missing {
            return Some(TypedExpr {
                ty: Ty::Error,
                kind: TypedExprKind::StructLit {
                    name: resolved_name,
                    fields: typed_fields,
                },
                span: call.span.clone(),
            });
        }
        Some(TypedExpr {
            ty: Ty::Named(resolved_name.clone(), vec![]),
            kind: TypedExprKind::StructLit {
                name: resolved_name,
                fields: typed_fields,
            },
            span: call.span.clone(),
        })
    }

    fn infer_call(
        &mut self,
        call: &ast::CallExpr,
        env: &mut LocalEnv,
        expected_return: Option<&Ty>,
    ) -> TypedExpr {
        self.check_call_effect(call, env);
        if let Expr::Ident(name, _) = call.callee.as_ref() {
            let is_spawn_target = self
                .spawn_target_span
                .as_ref()
                .is_some_and(|span| span == &call.span);
            if self.async_functions.contains(name) && !is_spawn_target {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "async shift `{name}` must be called with `spawn` inside `task_group`"
                    ))
                    .with_span(call.span.clone(), "direct async call")
                    .with_code("E0215"),
                );
            }
        }
        if let Some(constructor) = self.infer_enum_constructor_call(call, env) {
            return constructor;
        }
        if let Some(constructor) = self.infer_archetype_constructor_call(call, env) {
            return constructor;
        }
        if let Expr::Member(member) = call.callee.as_ref() {
            if member.field == "clone" {
                let receiver = self.infer_expr(&member.object, env);
                if matches!(&receiver.ty, Ty::Named(name, _) if name == "ByteBuffer") {
                    if !call.args.is_empty() {
                        self.sink.emit(
                            Diagnostic::error("ByteBuffer.clone() expects no arguments")
                                .with_span(call.span.clone(), "unexpected clone arguments")
                                .with_code("E0200"),
                        );
                    }
                    return TypedExpr {
                        ty: receiver.ty.clone(),
                        kind: TypedExprKind::Call {
                            callee: Box::new(TypedExpr {
                                kind: TypedExprKind::Ident("byte_buffer_clone_builtin".to_string()),
                                ty: Ty::Fn(
                                    vec![receiver.ty.clone()],
                                    Box::new(receiver.ty.clone()),
                                ),
                                span: member.span.clone(),
                            }),
                            args: vec![receiver],
                        },
                        span: call.span.clone(),
                    };
                }
            }
            if let Some(method_call) = self.infer_trait_method_call(call, member, env) {
                return method_call;
            }
        }

        if let Expr::Ident(name, _) = call.callee.as_ref() {
            if matches!(name.as_str(), "sizeof" | "alignof") {
                if call.args.len() != 1 {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "`{name}` expects exactly one expression, found {}",
                            call.args.len()
                        ))
                        .with_span(call.span.clone(), "layout query")
                        .with_code("E0200"),
                    );
                    return TypedExpr {
                        ty: Ty::Error,
                        kind: TypedExprKind::LayoutOf {
                            ty: Ty::Error,
                            alignment: name == "alignof",
                        },
                        span: call.span.clone(),
                    };
                }
                let argument = self.infer_expr(&call.args[0].value, env);
                return TypedExpr {
                    ty: Ty::Int,
                    kind: TypedExprKind::LayoutOf {
                        ty: argument.ty,
                        alignment: name == "alignof",
                    },
                    span: call.span.clone(),
                };
            }
        }
        if let Expr::Ident(name, _) = call.callee.as_ref() {
            if self.extern_functions.contains(name) && self.unsafe_depth == 0 {
                self.sink.emit(
                    Diagnostic::error(format!(
                        "call to foreign function `{name}` requires an unsafe block"
                    ))
                    .with_span(call.span.clone(), "foreign call")
                    .with_code("E0206"),
                );
            }
        }
        // Special handling for well-known constructors: Some, Ok, Err.
        let builtin_variant = match call.callee.as_ref() {
            Expr::Ident(name, _) => Some(name.as_str()),
            Expr::Member(member)
                if matches!(member.object.as_ref(), Expr::Ident(owner, _) if
                (owner == "Option" && matches!(member.field.as_str(), "Some" | "None"))
                    || (owner == "Result" && matches!(member.field.as_str(), "Ok" | "Err"))) =>
            {
                Some(member.field.as_str())
            }
            _ => None,
        };
        if let Some(name) = builtin_variant {
            match name {
                "Some" => {
                    let arg = self.infer_builtin_constructor_argument(call, "value", env);
                    let inner_ty = arg.ty.clone();
                    return TypedExpr {
                        ty: Ty::Option(Box::new(inner_ty)),
                        kind: TypedExprKind::Some(Box::new(arg)),
                        span: call.span.clone(),
                    };
                }
                "Ok" => {
                    let arg = self.infer_builtin_constructor_argument(call, "value", env);
                    let inner_ty = arg.ty.clone();
                    return TypedExpr {
                        ty: Ty::Result(Box::new(inner_ty), Box::new(Ty::Unknown)),
                        kind: TypedExprKind::Ok(Box::new(arg)),
                        span: call.span.clone(),
                    };
                }
                "Err" => {
                    let arg = self.infer_builtin_constructor_argument(call, "error", env);
                    let err_ty = arg.ty.clone();
                    return TypedExpr {
                        ty: Ty::Result(Box::new(Ty::Unknown), Box::new(err_ty)),
                        kind: TypedExprKind::Err(Box::new(arg)),
                        span: call.span.clone(),
                    };
                }
                _ => {}
            }
        }

        if let Expr::Ident(name, _) = call.callee.as_ref() {
            if let Some((enum_name, parameter_tys)) = self.enum_payload_variants.get(name).cloned()
            {
                let mut payloads: Vec<TypedExpr> = call
                    .args
                    .iter()
                    .map(|arg| self.infer_expr(&arg.value, env))
                    .collect();
                if payloads.len() != parameter_tys.len() {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "expected {} enum payload value(s), found {}",
                            parameter_tys.len(),
                            payloads.len()
                        ))
                        .with_span(call.span.clone(), "incorrect enum payload arity")
                        .with_code("E0200"),
                    );
                } else {
                    for (index, (payload, expected)) in
                        payloads.iter_mut().zip(&parameter_tys).enumerate()
                    {
                        coerce_numeric_literal(payload, expected);
                        if !payload.ty.compatible_with(expected) {
                            self.sink.emit(
                                Diagnostic::error(format!(
                                    "enum payload {} type mismatch: expected `{}`, found `{}`",
                                    index + 1,
                                    expected,
                                    payload.ty
                                ))
                                .with_span(payload.span.clone(), "payload type mismatch")
                                .with_code("E0200"),
                            );
                        }
                    }
                }
                return TypedExpr {
                    ty: Ty::Named(enum_name.clone(), vec![]),
                    kind: TypedExprKind::EnumConstruct {
                        enum_name,
                        variant: name.clone(),
                        payloads,
                    },
                    span: call.span.clone(),
                };
            }
        }

        // General call.
        let mut callee = match call.callee.as_ref() {
            Expr::Member(member) => {
                let object = self.infer_expr(&member.object, env);
                let field_ty = self.resolve_field(&object.ty, &member.field, &member.span);
                if member.field == "push" && matches!(&object.ty, Ty::List(_)) {
                    let mutable_target = matches!(
                        env.mutation_root(&object),
                        MutationRoot::Mutable | MutationRoot::External
                    );
                    if !mutable_target {
                        self.sink.emit(
                            Diagnostic::error(
                                "list.push requires a mutable local binding declared with `var`",
                            )
                            .with_span(member.span.clone(), "cannot mutate this list")
                            .with_code("E0200"),
                        );
                    }
                }
                TypedExpr {
                    ty: field_ty,
                    kind: TypedExprKind::Member {
                        object: Box::new(object),
                        field: member.field.clone(),
                    },
                    span: member.span.clone(),
                }
            }
            _ => self.infer_expr(&call.callee, env),
        };
        let mut args: Vec<TypedExpr> = call
            .args
            .iter()
            .map(|a| self.infer_expr(&a.value, env))
            .collect();
        let generic_params = match call.callee.as_ref() {
            Expr::Ident(name, _) => self
                .fn_generic_params
                .get(name)
                .cloned()
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let generic_names = generic_params
            .iter()
            .map(|param| param.name.clone())
            .collect::<HashSet<_>>();

        // Managed (ARC) builtins: infer the payload type `T` from the
        // argument instead of returning a blanket `Unknown`.
        //
        // This is what makes managed mode usable for a real structure.
        // `unowned_load_builtin: (Unowned<T>) -> T` written with an
        // `Unknown` return loses `T`, so every field type of a struct
        // that made a round trip through the heap came back untyped —
        // and because `Unknown` is compatible with everything, the loss
        // was silent: a `parent: Option<Unowned<Node>>` field inferred as
        // `Option<Arc<?>>` and the following call then failed with
        // `argument 1 type mismatch: expected Unowned<?>, found Arc<?>`.
        // Binding `T` from the argument keeps the payload's own type.
        let managed_ret = match &callee.kind {
            TypedExprKind::Ident(fname) => Self::managed_builtin_return(fname, &args),
            _ => None,
        };

        let ret_ty = match managed_ret {
            Some(ty) => ty,
            None => {
                if let Some((param_tys, ret)) = callable_signature(&callee.ty) {
                    // Check argument count & types if signature is known.
                    if args.len() != param_tys.len() {
                        // Argument count mismatch — emit but recover.
                        self.sink.emit(
                            Diagnostic::error(format!(
                                "expected {} argument(s), found {}",
                                param_tys.len(),
                                args.len()
                            ))
                            .with_code("E0200")
                            .with_types(
                                format!("{} argument(s)", param_tys.len()),
                                format!("{} argument(s)", args.len()),
                            ),
                        );
                    } else {
                        let mut bindings = HashMap::new();
                        for (arg, expected) in args.iter().zip(param_tys.iter()) {
                            if generic_params.is_empty() {
                                Self::bind_generic_type(&mut bindings, expected, &arg.ty);
                            } else {
                                Self::bind_declared_generic_type(
                                    &mut bindings,
                                    &generic_names,
                                    expected,
                                    &arg.ty,
                                );
                            }
                        }
                        if let Some(expected_return) = expected_return {
                            Self::bind_declared_generic_type(
                                &mut bindings,
                                &generic_names,
                                &ret,
                                expected_return,
                            );
                        }
                        for (i, (arg, expected)) in
                            args.iter_mut().zip(param_tys.iter()).enumerate()
                        {
                            let expected = Self::substitute_generic_type(expected, &bindings);
                            coerce_numeric_literal(arg, &expected);
                            if !arg.ty.compatible_with(&expected) {
                                self.sink.emit(
                                    Diagnostic::error(format!(
                                        "argument {} type mismatch: expected `{}`, found `{}`",
                                        i + 1,
                                        expected,
                                        arg.ty
                                    ))
                                    .with_code("E0200")
                                    .with_span(arg.span.clone(), "here")
                                    .with_types(expected.to_string(), arg.ty.to_string()),
                                );
                            }
                        }
                    }
                    let mut bindings = HashMap::new();
                    for (arg, expected) in args.iter().zip(param_tys.iter()) {
                        if generic_params.is_empty() {
                            Self::bind_generic_type(&mut bindings, expected, &arg.ty);
                        } else {
                            Self::bind_declared_generic_type(
                                &mut bindings,
                                &generic_names,
                                expected,
                                &arg.ty,
                            );
                        }
                    }
                    if let Some(expected_return) = expected_return {
                        Self::bind_declared_generic_type(
                            &mut bindings,
                            &generic_names,
                            &ret,
                            expected_return,
                        );
                    }
                    Self::substitute_generic_type(&ret, &bindings)
                } else if matches!(callee.ty, Ty::Error) {
                    Ty::Error
                } else {
                    Ty::Unknown
                }
            }
        };

        let mut generic_bounds_ok = true;
        let mut generic_bindings = HashMap::new();
        if !generic_params.is_empty() {
            if let Some((param_tys, _)) = callable_signature(&callee.ty) {
                for (arg, expected) in args.iter().zip(param_tys.iter()) {
                    Self::bind_declared_generic_type(
                        &mut generic_bindings,
                        &generic_names,
                        expected,
                        &arg.ty,
                    );
                }
                if let Some(expected_return) = expected_return {
                    if let Some((_, ret)) = callable_signature(&callee.ty) {
                        Self::bind_declared_generic_type(
                            &mut generic_bindings,
                            &generic_names,
                            ret,
                            expected_return,
                        );
                    }
                }
            }
            for param in &generic_params {
                match generic_bindings.get(&param.name) {
                    Some(ty) if !matches!(ty, Ty::Unknown | Ty::Error) => {
                        for bound in &param.bounds {
                            if !self.type_implements_trait(bound, ty) {
                                generic_bounds_ok = false;
                                self.sink.emit(
                                    Diagnostic::error(format!(
                                        "type `{ty}` does not satisfy trait bound `{bound}` for generic parameter `{}`",
                                        param.name
                                    ))
                                    .with_span(call.span.clone(), "generic bound not satisfied")
                                    .with_code("E0305"),
                                );
                            }
                        }
                    }
                    _ => {
                        generic_bounds_ok = false;
                        self.sink.emit(
                            Diagnostic::error(format!(
                                "cannot infer generic parameter `{}`",
                                param.name
                            ))
                            .with_span(
                                call.span.clone(),
                                "provide an argument that determines this type",
                            )
                            .with_code("E0306"),
                        );
                    }
                }
            }
        }
        if !generic_params.is_empty() && generic_bounds_ok {
            if let Expr::Ident(function_name, _) = call.callee.as_ref() {
                if let Some(specialized_name) = self.request_specialization(
                    function_name,
                    &generic_params,
                    &generic_bindings,
                    &call.span,
                ) {
                    callee.kind = TypedExprKind::Ident(specialized_name);
                }
            }
        }

        TypedExpr {
            ty: ret_ty,
            kind: TypedExprKind::Call {
                callee: Box::new(callee),
                args,
            },
            span: call.span.clone(),
        }
    }

    fn infer_trait_method_call(
        &mut self,
        call: &ast::CallExpr,
        member: &ast::MemberExpr,
        env: &mut LocalEnv,
    ) -> Option<TypedExpr> {
        let is_trait_method = self
            .trait_defs
            .values()
            .any(|methods| methods.iter().any(|(name, _)| name == &member.field));
        if !is_trait_method {
            return None;
        }

        let receiver = self.infer_expr(&member.object, env);
        if receiver.ty.is_error() {
            return Some(TypedExpr {
                ty: Ty::Error,
                kind: TypedExprKind::Ident(member.field.clone()),
                span: call.span.clone(),
            });
        }
        let generic_param = match &receiver.ty {
            Ty::Named(name, args) if args.is_empty() => self
                .current_generic_params
                .iter()
                .find(|param| param.name == *name)
                .cloned(),
            _ => None,
        };
        if let Some(generic_param) = generic_param {
            let bound_trait = generic_param.bounds.iter().find(|bound| {
                self.trait_defs
                    .get(*bound)
                    .is_some_and(|methods| methods.iter().any(|(name, _)| name == &member.field))
            });
            if let Some(trait_name) = bound_trait.cloned() {
                return Some(self.infer_generic_bound_trait_method_call(
                    call,
                    member,
                    env,
                    &receiver,
                    &trait_name,
                ));
            }
            self.sink.emit(
                Diagnostic::error(format!(
                    "generic parameter `{}` requires a trait bound for method `{}`",
                    generic_param.name, member.field
                ))
                .with_span(member.span.clone(), "missing generic trait bound")
                .with_code("E0305"),
            );
            return Some(TypedExpr {
                ty: Ty::Error,
                kind: TypedExprKind::Ident(member.field.clone()),
                span: call.span.clone(),
            });
        }
        let candidates: Vec<TraitMethodImpl> = self
            .trait_impl_methods
            .iter()
            .filter(|implementation| {
                implementation.method_name == member.field && {
                    let receiver_base = match &receiver.ty {
                        Ty::Reference(inner, _) => inner.as_ref(),
                        other => other,
                    };
                    let mut bindings = HashMap::new();
                    Self::bind_generic_type(
                        &mut bindings,
                        &implementation.receiver_ty,
                        receiver_base,
                    );
                    let bound_receiver =
                        Self::substitute_generic_type(&implementation.receiver_ty, &bindings);
                    bound_receiver.compatible_with(receiver_base)
                }
            })
            .cloned()
            .collect();
        if candidates.is_empty() {
            return None;
        }
        if candidates.len() > 1 {
            let traits = candidates
                .iter()
                .map(|candidate| candidate.trait_name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            self.sink.emit(
                Diagnostic::error(format!(
                    "trait method `{}` is ambiguous for `{}` (implemented by {traits})",
                    member.field, receiver.ty
                ))
                .with_span(member.span.clone(), "ambiguous trait method")
                .with_code("E0304"),
            );
            return Some(TypedExpr {
                ty: Ty::Error,
                kind: TypedExprKind::Ident(member.field.clone()),
                span: call.span.clone(),
            });
        }

        let implementation = &candidates[0];
        let mut bindings = HashMap::new();
        Self::bind_generic_type(&mut bindings, &implementation.receiver_ty, &receiver.ty);
        let implementation_params = implementation
            .params
            .iter()
            .map(|ty| Self::substitute_generic_type(ty, &bindings))
            .collect::<Vec<_>>();
        let implementation_return =
            Self::substitute_generic_type(&implementation.return_ty, &bindings);
        let self_param_ty = Self::substitute_generic_type(&implementation.self_param_ty, &bindings);
        let receiver_argument = match &self_param_ty {
            Ty::Reference(inner, mutable) if !matches!(receiver.ty, Ty::Reference(_, _)) => {
                if !inner.compatible_with(&receiver.ty) {
                    self.emit_mismatch(
                        inner,
                        &receiver.ty,
                        &receiver.span,
                        "trait method receiver",
                    );
                    receiver.clone()
                } else if *mutable
                    && !matches!(&receiver.kind, TypedExprKind::Ident(name) if env.is_mutable(name))
                {
                    self.sink.emit(
                        Diagnostic::error("a mutable-reference method requires a mutable receiver")
                            .with_span(receiver.span.clone(), "cannot mutably borrow this receiver")
                            .with_code("E0200"),
                    );
                    receiver.clone()
                } else {
                    TypedExpr {
                        ty: self_param_ty.clone(),
                        kind: TypedExprKind::UnaryOp {
                            op: if *mutable {
                                UnaryOp::AddressOfMut
                            } else {
                                UnaryOp::AddressOf
                            },
                            operand: Box::new(receiver.clone()),
                        },
                        span: receiver.span.clone(),
                    }
                }
            }
            _ => {
                if !self_param_ty.compatible_with(&receiver.ty) {
                    self.emit_mismatch(
                        &self_param_ty,
                        &receiver.ty,
                        &receiver.span,
                        "trait method receiver",
                    );
                }
                receiver.clone()
            }
        };
        let mut explicit_args: Vec<TypedExpr> = call
            .args
            .iter()
            .map(|arg| self.infer_expr(&arg.value, env))
            .collect();
        if explicit_args.len() != implementation_params.len() {
            self.sink.emit(
                Diagnostic::error(format!(
                    "trait method `{}` expects {} argument(s), found {}",
                    member.field,
                    implementation_params.len(),
                    explicit_args.len()
                ))
                .with_span(call.span.clone(), "incorrect trait method argument count")
                .with_code("E0200"),
            );
        } else {
            for (index, (arg, expected)) in explicit_args
                .iter_mut()
                .zip(&implementation_params)
                .enumerate()
            {
                coerce_numeric_literal(arg, expected);
                if !arg.ty.compatible_with(expected) {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "argument {} type mismatch for trait method `{}`: expected `{}`, found `{}`",
                            index + 1,
                            member.field,
                            expected,
                            arg.ty
                        ))
                        .with_span(arg.span.clone(), "here")
                        .with_code("E0200")
                        .with_types(expected.to_string(), arg.ty.to_string()),
                    );
                }
            }
        }

        let mut args = Vec::with_capacity(explicit_args.len() + 1);
        args.push(receiver_argument.clone());
        args.extend(explicit_args);
        let mut param_tys = vec![receiver_argument.ty.clone()];
        param_tys.extend(implementation_params.iter().cloned());
        Some(TypedExpr {
            ty: implementation_return.clone(),
            kind: TypedExprKind::Call {
                callee: Box::new(TypedExpr {
                    ty: Ty::Fn(param_tys, Box::new(implementation_return.clone())),
                    kind: TypedExprKind::Ident(implementation.function_name.clone()),
                    span: member.span.clone(),
                }),
                args,
            },
            span: call.span.clone(),
        })
    }

    fn infer_generic_bound_trait_method_call(
        &mut self,
        call: &ast::CallExpr,
        member: &ast::MemberExpr,
        env: &mut LocalEnv,
        receiver: &TypedExpr,
        trait_name: &str,
    ) -> TypedExpr {
        let trait_method = self
            .trait_defs
            .get(trait_name)
            .and_then(|methods| methods.iter().find(|(name, _)| name == &member.field))
            .map(|(_, signature)| signature.clone());
        let Some((trait_params, trait_return)) = trait_method else {
            self.sink.emit(
                Diagnostic::error(format!(
                    "trait `{trait_name}` does not declare method `{}`",
                    member.field
                ))
                .with_span(member.span.clone(), "unknown trait method")
                .with_code("E0305"),
            );
            return TypedExpr {
                ty: Ty::Error,
                kind: TypedExprKind::Ident(member.field.clone()),
                span: call.span.clone(),
            };
        };
        let has_explicit_self = self
            .trait_method_explicit_self
            .contains(&(trait_name.to_string(), member.field.clone()));
        let method_params = trait_params
            .iter()
            .skip(usize::from(has_explicit_self))
            .map(|ty| substitute_trait_self(ty, &receiver.ty))
            .collect::<Vec<_>>();
        let return_ty = substitute_trait_self(&trait_return, &receiver.ty);
        let self_param_ty = if has_explicit_self {
            trait_params
                .first()
                .map(|ty| substitute_trait_self(ty, &receiver.ty))
                .unwrap_or_else(|| receiver.ty.clone())
        } else {
            receiver.ty.clone()
        };
        let receiver_argument = match &self_param_ty {
            Ty::Reference(inner, mutable) if !matches!(receiver.ty, Ty::Reference(_, _)) => {
                if !inner.compatible_with(&receiver.ty) {
                    self.emit_mismatch(
                        inner,
                        &receiver.ty,
                        &receiver.span,
                        "trait method receiver",
                    );
                    receiver.clone()
                } else if *mutable
                    && !matches!(&receiver.kind, TypedExprKind::Ident(name) if env.is_mutable(name))
                {
                    self.sink.emit(
                        Diagnostic::error("a mutable-reference method requires a mutable receiver")
                            .with_span(receiver.span.clone(), "cannot mutably borrow this receiver")
                            .with_code("E0200"),
                    );
                    receiver.clone()
                } else {
                    TypedExpr {
                        ty: self_param_ty.clone(),
                        kind: TypedExprKind::UnaryOp {
                            op: if *mutable {
                                UnaryOp::AddressOfMut
                            } else {
                                UnaryOp::AddressOf
                            },
                            operand: Box::new(receiver.clone()),
                        },
                        span: receiver.span.clone(),
                    }
                }
            }
            _ => receiver.clone(),
        };
        let mut explicit_args = call
            .args
            .iter()
            .map(|arg| self.infer_expr(&arg.value, env))
            .collect::<Vec<_>>();
        if explicit_args.len() != method_params.len() {
            self.sink.emit(
                Diagnostic::error(format!(
                    "trait method `{}` expects {} argument(s), found {}",
                    member.field,
                    method_params.len(),
                    explicit_args.len()
                ))
                .with_span(call.span.clone(), "incorrect trait method argument count")
                .with_code("E0200"),
            );
        } else {
            for (index, (arg, expected)) in explicit_args.iter_mut().zip(&method_params).enumerate()
            {
                coerce_numeric_literal(arg, expected);
                if !arg.ty.compatible_with(expected) {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "argument {} type mismatch for trait method `{}`: expected `{}`, found `{}`",
                            index + 1,
                            member.field,
                            expected,
                            arg.ty
                        ))
                        .with_span(arg.span.clone(), "here")
                        .with_code("E0200")
                        .with_types(expected.to_string(), arg.ty.to_string()),
                    );
                }
            }
        }
        let mut args = Vec::with_capacity(explicit_args.len() + 1);
        args.push(receiver_argument.clone());
        args.extend(explicit_args);
        let mut param_tys = vec![receiver_argument.ty.clone()];
        param_tys.extend(method_params);
        TypedExpr {
            ty: return_ty.clone(),
            kind: TypedExprKind::Call {
                callee: Box::new(TypedExpr {
                    ty: Ty::Fn(param_tys, Box::new(return_ty)),
                    kind: TypedExprKind::Ident(format!(
                        "__noct_bound_trait_{trait_name}_{}",
                        member.field
                    )),
                    span: member.span.clone(),
                }),
                args,
            },
            span: call.span.clone(),
        }
    }

    // ── Binary op inference ───────────────────────────────────────────────────

    /// The payload type `T` of a managed wrapper: `Arc<T>` -> `T`,
    /// `Weak<T>`/`Unowned<T>` likewise. Anything else (including a bare
    /// `Unknown`) yields `Unknown`, which keeps the signature lenient
    /// rather than wrong.
    fn managed_payload(ty: &Ty) -> Ty {
        match ty {
            Ty::Named(name, args)
                if args.len() == 1 && matches!(name.as_str(), "Arc" | "Weak" | "Unowned") =>
            {
                args[0].clone()
            }
            _ => Ty::Unknown,
        }
    }

    /// Return type of a managed builtin, with `T` bound from its
    /// argument. `None` means "not a managed builtin", so the caller
    /// falls through to ordinary signature lookup.
    ///
    /// The `fn_sigs` table still carries the monomorphic form, and is what
    /// checks arity and the wrapper NAME (`arc_retain_builtin` on a `Weak`
    /// is still an `E0200`). This function only refines the result type,
    /// which the table cannot express.
    fn managed_builtin_return(name: &str, args: &[TypedExpr]) -> Option<Ty> {
        let arg_ty = |i: usize| -> Ty { args.get(i).map(|a| a.ty.clone()).unwrap_or(Ty::Unknown) };
        let wrap = |n: &str, t: Ty| Ty::Named(n.to_string(), vec![t]);
        Some(match name {
            // `T -> Arc<T>`
            "heap_alloc_builtin" => wrap("Arc", arg_ty(0)),
            // `Arc<T> -> Arc<T>`: the same strong reference, returned so
            // the count bump is usable as a value.
            "arc_retain_builtin" => arg_ty(0),
            // `Arc<T> -> ()`
            "arc_release_builtin" => Ty::Unit,
            // `Arc<T> -> T`: the pointee's own type, bound from the
            // argument. Cannot fail — holding an `Arc` means the object is
            // alive — which is what distinguishes it from `unowned_load`.
            "arc_load_builtin" => Self::managed_payload(&arg_ty(0)),
            // `Arc<T> -> Int`: identity is not generic in the payload.
            "arc_id_builtin" => Ty::Int,
            // `([Arc<T>], [Arc<T>]) -> [Int]`: literal positions, not
            // payload-dependent, so the return type is fixed.
            "arc_identity_diff_builtin" => Ty::List(Box::new(Ty::Int)),
            // `Arc<T> -> Weak<T>`
            "weak_create_builtin" => wrap("Weak", Self::managed_payload(&arg_ty(0))),
            // `Weak<T> -> Option<Arc<T>>`
            "weak_load_builtin" => {
                Ty::Option(Box::new(wrap("Arc", Self::managed_payload(&arg_ty(0)))))
            }
            // `Arc<T> -> Unowned<T>`
            "unowned_create_builtin" => wrap("Unowned", Self::managed_payload(&arg_ty(0))),
            // `Unowned<T> -> T`: the pointee's own type comes back intact.
            "unowned_load_builtin" => Self::managed_payload(&arg_ty(0)),
            _ => return None,
        })
    }

    fn infer_binop(&mut self, bo: &ast::BinOpExpr, env: &mut LocalEnv) -> TypedExpr {
        let mut left = self.infer_expr(&bo.left, env);
        let mut right = self.infer_expr(&bo.right, env);
        if left.ty.is_integer() && right.ty.is_integer() {
            coerce_numeric_literal(&mut left, &right.ty);
            coerce_numeric_literal(&mut right, &left.ty);
        } else if left.ty.is_float() && right.ty.is_float() {
            coerce_numeric_literal(&mut left, &right.ty);
            coerce_numeric_literal(&mut right, &left.ty);
        } else if left.ty.is_raw_ptr() {
            coerce_numeric_literal(&mut right, &left.ty);
        } else if right.ty.is_raw_ptr() {
            coerce_numeric_literal(&mut left, &right.ty);
        }

        let result_ty = match &bo.op {
            // Arithmetic — result type = operand type (must be numeric).
            // String concatenation: String + String -> String
            BinOp::Add => {
                if left.ty == Ty::String && right.ty == Ty::String {
                    Ty::String
                } else if left.ty.is_raw_ptr() && right.ty.is_integer() {
                    left.ty.clone()
                } else if !left.ty.compatible_with(&right.ty) {
                    self.emit_mismatch(&left.ty, &right.ty, &bo.span, "binary operands");
                    left.ty.clone()
                } else {
                    // Numeric primitives
                    match &left.ty {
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
                        | Ty::Unknown
                        | Ty::Error => left.ty.clone(),
                        _ => left.ty.clone(),
                    }
                }
            }
            BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Rem => {
                if matches!(&bo.op, BinOp::Sub) && left.ty.is_raw_ptr() && right.ty.is_integer() {
                    left.ty.clone()
                } else if matches!(&bo.op, BinOp::Sub)
                    && left.ty.is_raw_ptr()
                    && right.ty.is_raw_ptr()
                {
                    Ty::Int
                } else {
                    if !left.ty.compatible_with(&right.ty) {
                        self.emit_mismatch(&left.ty, &right.ty, &bo.span, "binary operands");
                    }
                    // Both numeric primitives → use left type.
                    match &left.ty {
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
                        | Ty::Unknown
                        | Ty::Error => left.ty.clone(),
                        _ => {
                            // Non-numeric — emit but recover with left type.
                            left.ty.clone()
                        }
                    }
                }
            }
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => {
                if !left.ty.is_integer() && !matches!(left.ty, Ty::Unknown | Ty::Error) {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "bitwise operator requires integer operands, found `{}`",
                            left.ty
                        ))
                        .with_span(bo.span.clone(), "invalid left operand")
                        .with_code("E0200"),
                    );
                }
                if !right.ty.is_integer() && !matches!(right.ty, Ty::Unknown | Ty::Error) {
                    self.sink.emit(
                        Diagnostic::error(format!(
                            "bitwise operator requires integer operands, found `{}`",
                            right.ty
                        ))
                        .with_span(bo.span.clone(), "invalid right operand")
                        .with_code("E0200"),
                    );
                }
                if !left.ty.compatible_with(&right.ty) {
                    self.emit_mismatch(&left.ty, &right.ty, &bo.span, "bitwise operands");
                }
                left.ty.clone()
            }

            // Comparison — always Bool.
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
                if !left.ty.compatible_with(&right.ty) {
                    self.emit_mismatch(&left.ty, &right.ty, &bo.span, "comparison operands");
                }
                Ty::Bool
            }

            // Logical — Bool in, Bool out.
            BinOp::And | BinOp::Or => {
                if !left.ty.compatible_with(&Ty::Bool) {
                    self.emit_mismatch(&Ty::Bool, &left.ty, &bo.span, "logical operand");
                }
                if !right.ty.compatible_with(&Ty::Bool) {
                    self.emit_mismatch(&Ty::Bool, &right.ty, &bo.span, "logical operand");
                }
                Ty::Bool
            }

            // Range — Unknown in M0.
            BinOp::Range | BinOp::RangeInclusive => Ty::Unknown,

            // Coalesce `??` — left must be Option<T>, result is T.
            // Produces the dedicated HIR `Coalesce` node (not a generic
            // `BinOp`): NIR lowering and the interpreter both key off that
            // node for short-circuit evaluation. Lowering `??` as a plain
            // binary op would evaluate both sides and miscompile the merge.
            BinOp::Coalesce => {
                let inner_ty = match &left.ty {
                    Ty::Option(inner) => *inner.clone(),
                    Ty::Unknown | Ty::Error => right.ty.clone(),
                    _ => {
                        // Not Option; still recover with right type.
                        right.ty.clone()
                    }
                };
                return TypedExpr {
                    ty: inner_ty,
                    kind: TypedExprKind::Coalesce {
                        left: Box::new(left),
                        right: Box::new(right),
                    },
                    span: bo.span.clone(),
                };
            }
        };

        TypedExpr {
            ty: result_ty,
            kind: TypedExprKind::BinOp {
                op: bo.op.clone(),
                left: Box::new(left),
                right: Box::new(right),
            },
            span: bo.span.clone(),
        }
    }

    // ── Field resolution ──────────────────────────────────────────────────────

    fn resolve_field(&mut self, obj_ty: &Ty, field: &str, span: &Span) -> Ty {
        match obj_ty {
            Ty::Reference(inner, _) => self.resolve_field(inner, field, span),
            Ty::Named(name, args) if name == "ChangeEvent" && field == "value" => {
                args.first().cloned().unwrap_or(Ty::Unknown)
            }
            Ty::Named(name, _) => {
                if let Some(TypeDef::Struct(fields)) = self.type_defs.get(name.as_str()) {
                    if let Some((_, ty)) = fields.iter().find(|(n, _)| n == field) {
                        return ty.clone();
                    }
                    self.sink.emit(
                        Diagnostic::error(format!("struct `{name}` has no field `{field}`"))
                            .with_span(span.clone(), "field access")
                            .with_code("E0204"),
                    );
                    Ty::Error
                } else {
                    // Named type not in our type_defs (e.g. external / stdlib).
                    // Return Unknown rather than erroring — we can't know the
                    // field / method type without an import.
                    Ty::Unknown
                }
            }
            // Primitive types (String, Int, etc.) may have stdlib methods.
            // In M0 we have no stdlib type information, so treat any field /
            // method access on a primitive as returning Unknown rather than
            // emitting a false-positive E0204.
            Ty::String
            | Ty::Int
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
            | Ty::Char => Ty::Unknown,
            Ty::List(elem_ty) => {
                let elem = *elem_ty.clone();
                match field {
                    "length" => Ty::Int,
                    "filter" => Ty::Fn(
                        vec![Ty::Fn(vec![elem.clone()], Box::new(Ty::Bool))],
                        Box::new(Ty::List(Box::new(elem.clone()))),
                    ),
                    "map" => Ty::Fn(
                        vec![Ty::Fn(vec![elem.clone()], Box::new(Ty::Unknown))],
                        Box::new(Ty::List(Box::new(Ty::Unknown))),
                    ),
                    "sort" => Ty::Fn(
                        vec![Ty::Fn(vec![elem.clone(), elem.clone()], Box::new(Ty::Int))],
                        Box::new(Ty::Unit),
                    ),
                    "push" => Ty::Fn(vec![elem], Box::new(Ty::Unit)),
                    _ => {
                        self.sink.emit(
                            Diagnostic::error(format!("list has no method `{field}`"))
                                .with_span(span.clone(), "method access")
                                .with_code("E0204"),
                        );
                        Ty::Error
                    }
                }
            }
            Ty::FixedArray(_, _) => {
                if field == "length" {
                    Ty::Int
                } else {
                    self.sink.emit(
                        Diagnostic::error(format!("fixed array has no field `{field}`"))
                            .with_span(span.clone(), "field access")
                            .with_code("E0204"),
                    );
                    Ty::Error
                }
            }
            Ty::Tuple(elements) => {
                let Ok(index) = field.parse::<usize>() else {
                    self.sink.emit(
                        Diagnostic::error(format!("tuple has no field `{field}`"))
                            .with_span(span.clone(), "tuple field access")
                            .with_code("E0204"),
                    );
                    return Ty::Error;
                };
                elements.get(index).cloned().unwrap_or_else(|| {
                    self.sink.emit(
                        Diagnostic::error(format!("tuple index `{index}` is out of bounds"))
                            .with_span(span.clone(), "tuple field access")
                            .with_code("E0204"),
                    );
                    Ty::Error
                })
            }
            Ty::Unknown | Ty::Error => Ty::Unknown,
            _ => {
                // Compound type (Option, Result, List, …) — emit E0204 only
                // for clearly non-record types where field access makes no
                // semantic sense.
                self.sink.emit(
                    Diagnostic::error(format!("type `{obj_ty}` has no field `{field}`"))
                        .with_span(span.clone(), "field access")
                        .with_code("E0204"),
                );
                Ty::Error
            }
        }
    }

    // ── Diagnostic helpers ────────────────────────────────────────────────────

    fn emit_mismatch(&mut self, expected: &Ty, found: &Ty, span: &Span, context: &str) {
        self.sink.emit(
            Diagnostic::error(format!(
                "type mismatch in {context}: expected `{expected}`, found `{found}`"
            ))
            .with_span(span.clone(), "here")
            .with_types(expected.to_string(), found.to_string())
            .with_code("E0200"),
        );
    }

    fn emit_unknown_ident(&mut self, name: &str, span: &Span, env: &LocalEnv) {
        let mut candidates: Vec<String> = env
            .scopes
            .iter()
            .flat_map(|scope| scope.keys())
            .filter(|candidate| is_one_edit_apart(name, candidate))
            .cloned()
            .collect();
        candidates.sort();
        candidates.dedup();

        let mut diagnostic = Diagnostic::error(format!("unknown identifier `{name}`"))
            .with_span(span.clone(), "not found in this scope")
            .with_code("E0201");
        if let [candidate] = candidates.as_slice() {
            diagnostic = diagnostic.with_suggestion(crate::diagnostics::Suggestion {
                message: format!("Replace `{name}` with the in-scope name `{candidate}`."),
                replacement: candidate.clone(),
                span: span.clone(),
            });
        }
        self.sink.emit(diagnostic);
    }
}

fn is_one_edit_apart(left: &str, right: &str) -> bool {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    if left.len().abs_diff(right.len()) > 1 {
        return false;
    }

    if left.len() == right.len() {
        return left
            .iter()
            .zip(&right)
            .filter(|(left, right)| left != right)
            .count()
            == 1;
    }

    let (shorter, longer) = if left.len() < right.len() {
        (&left, &right)
    } else {
        (&right, &left)
    };
    let mut short_index = 0;
    let mut long_index = 0;
    let mut skipped = false;
    while short_index < shorter.len() && long_index < longer.len() {
        if shorter[short_index] == longer[long_index] {
            short_index += 1;
            long_index += 1;
        } else if skipped {
            return false;
        } else {
            skipped = true;
            long_index += 1;
        }
    }
    true
}

fn is_ui_token_family(name: &str) -> bool {
    matches!(
        name,
        "Space" | "Color" | "Typography" | "Shape" | "Elevation" | "Tone" | "Theme" | "Projection"
    )
}

pub fn ui_token_members(family: &str) -> &'static [&'static str] {
    match family {
        "Space" => &["XSmall", "Small", "Medium", "Large", "XLarge", "XXLarge"],
        "Color" => &[
            "Background",
            "Surface",
            "Foreground",
            "Muted",
            "Accent",
            "Border",
            "Danger",
            "Success",
            "Warning",
            "Focus",
        ],
        "Typography" => &["Caption", "Body", "Subtitle", "Title", "Display"],
        "Shape" => &["Small", "Medium", "Large"],
        "Elevation" => &["Flat", "Low", "High"],
        "Tone" => &[
            "Default", "Muted", "Primary", "Danger", "Success", "Warning",
        ],
        "Theme" => &["Noctivue", "Native"],
        "Projection" => &["Auto", "Native", "Custom"],
        _ => &[],
    }
}

pub fn ui_component_names() -> &'static [&'static str] {
    &[
        "button",
        "canvas",
        "card",
        "check_box",
        "column",
        "dialog",
        "divider",
        "grid",
        "heading",
        "icon",
        "image",
        "lazy_column",
        "paragraph",
        "positioned",
        "progress",
        "radio_button",
        "row",
        "scroll",
        "select",
        "slider",
        "spacer",
        "stack",
        "switch",
        "text",
        "text_area",
        "text_field",
    ]
}

pub fn ui_component_properties(name: &str) -> Vec<&'static str> {
    ui_component_spec(name)
        .map(|spec| {
            spec.properties
                .into_iter()
                .map(|property| property.name)
                .collect()
        })
        .unwrap_or_default()
}

pub fn ui_component_events(name: &str) -> Vec<&'static str> {
    ui_component_spec(name)
        .map(|spec| spec.events.to_vec())
        .unwrap_or_default()
}

pub fn ui_component_hover(name: &str) -> Option<(String, String)> {
    let spec = ui_component_spec(name)?;
    let properties = spec
        .properties
        .iter()
        .map(|property| {
            format!(
                "{}{}: {}",
                property.name,
                if property.optional { "?" } else { "" },
                ui_property_type_name(property.ty)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let children = match spec.children {
        UiChildren::Leaf => "does not accept child components",
        UiChildren::Many => "accepts zero or more child components",
        UiChildren::One => "requires exactly one child component",
        UiChildren::KeyedRows => "requires one keyed `for` row builder",
    };
    let events = if spec.events.is_empty() {
        "No events are supported.".to_string()
    } else {
        format!("Supported events: {}.", spec.events.join(", "))
    };
    Some((
        format!("{name}({properties})"),
        format!("{children}. {events}"),
    ))
}

fn ui_property_type_name(property: UiPropertyType) -> &'static str {
    match property {
        UiPropertyType::Int => "Int",
        UiPropertyType::Float => "Float",
        UiPropertyType::Bool => "Bool",
        UiPropertyType::String => "String",
        UiPropertyType::Space => "Space",
        UiPropertyType::Tone => "Tone",
        UiPropertyType::Projection => "Projection",
        UiPropertyType::IconName => "IconName",
        UiPropertyType::AssetRef => "AssetRef",
        UiPropertyType::Choices => "List[Choice]",
    }
}

fn ui_token_member_exists(family: &str, member: &str) -> bool {
    ui_token_members(family).contains(&member)
}

fn ui_stmt_span(stmt: &Stmt) -> Span {
    match stmt {
        Stmt::Let(value) => value.span.clone(),
        Stmt::Var(value) => value.span.clone(),
        Stmt::State(value) => value.span.clone(),
        Stmt::Assign(value) => value.span.clone(),
        Stmt::Expr(value) => value.span(),
        Stmt::Return(value) => value.span.clone(),
        Stmt::Break(value) => value.span.clone(),
        Stmt::Continue(span) => span.clone(),
        Stmt::Defer(value) => value.span.clone(),
        Stmt::If(value) => value.span.clone(),
        Stmt::While(value) => value.span.clone(),
        Stmt::Loop(value) => value.span.clone(),
        Stmt::For(value) => value.span.clone(),
        Stmt::Match(value) => value.span.clone(),
        Stmt::TaskGroup(value) => value.span.clone(),
        Stmt::Unsafe(value) => value.span.clone(),
        Stmt::Function(value) => value.span.clone(),
        Stmt::Task(value) => value.span.clone(),
        Stmt::Struct(value) => value.span.clone(),
        Stmt::BareField(value) => value.span.clone(),
        Stmt::Decl(value) => value.span.clone(),
        Stmt::UiEvent(value) => value.span.clone(),
        Stmt::UiFor(value) => value.span.clone(),
        Stmt::UiField(value) => value.span.clone(),
    }
}

fn ui_block_has_await(block: &Block) -> bool {
    block.stmts.iter().any(ui_stmt_has_await)
}

fn collect_ui_event_return_types(stmts: &[TypedStmt], types: &mut Vec<Ty>) {
    for stmt in stmts {
        match &stmt.kind {
            TypedStmtKind::Return(value) => {
                types.push(value.as_ref().map_or(Ty::Unit, |expr| expr.ty.clone()));
            }
            TypedStmtKind::If {
                then_body,
                else_body,
                ..
            } => {
                collect_ui_event_return_types(then_body, types);
                if let Some(else_body) = else_body {
                    collect_ui_event_return_types(else_body, types);
                }
            }
            TypedStmtKind::While { body, .. }
            | TypedStmtKind::Loop { body }
            | TypedStmtKind::For { body, .. }
            | TypedStmtKind::Unsafe(body)
            | TypedStmtKind::TaskGroup(body) => collect_ui_event_return_types(body, types),
            TypedStmtKind::Match { arms, .. } => {
                for arm in arms {
                    collect_ui_event_return_types(&arm.body, types);
                }
            }
            _ => {}
        }
    }
}

fn ui_event_stmts_fall_through(stmts: &[TypedStmt]) -> bool {
    for stmt in stmts {
        let falls_through = match &stmt.kind {
            TypedStmtKind::Return(_) => false,
            TypedStmtKind::If {
                then_body,
                else_body: Some(else_body),
                ..
            } => ui_event_stmts_fall_through(then_body) || ui_event_stmts_fall_through(else_body),
            TypedStmtKind::Match { arms, .. } if !arms.is_empty() => arms
                .iter()
                .any(|arm| ui_event_stmts_fall_through(&arm.body)),
            _ => true,
        };
        if !falls_through {
            return false;
        }
    }
    true
}

fn ui_stmt_has_await(stmt: &Stmt) -> bool {
    match stmt {
        Stmt::Let(value) => ui_expr_has_await(&value.value),
        Stmt::Var(value) => ui_expr_has_await(&value.value),
        Stmt::State(value) => ui_expr_has_await(&value.value),
        Stmt::Assign(value) => ui_expr_has_await(&value.target) || ui_expr_has_await(&value.value),
        Stmt::Expr(value) => ui_expr_has_await(value),
        Stmt::Return(value) => value.value.as_ref().is_some_and(ui_expr_has_await),
        Stmt::Break(value) => value.value.as_ref().is_some_and(ui_expr_has_await),
        Stmt::Defer(value) => ui_expr_has_await(&value.value),
        Stmt::If(value) => {
            ui_expr_has_await(&value.condition)
                || ui_block_has_await(&value.then_block)
                || value.else_if_clauses.iter().any(|(condition, body)| {
                    ui_expr_has_await(condition) || ui_block_has_await(body)
                })
                || value.else_block.as_ref().is_some_and(ui_block_has_await)
        }
        Stmt::While(value) => {
            ui_expr_has_await(&value.condition) || ui_block_has_await(&value.body)
        }
        Stmt::Loop(value) => ui_block_has_await(&value.body),
        Stmt::For(value) => ui_expr_has_await(&value.iterable) || ui_block_has_await(&value.body),
        Stmt::Match(value) => {
            ui_expr_has_await(&value.scrutinee)
                || value.arms.iter().any(|arm| {
                    arm.guard.as_ref().is_some_and(ui_expr_has_await)
                        || match &arm.body {
                            MatchBody::Block(body) => ui_block_has_await(body),
                            MatchBody::Expr(expr) => ui_expr_has_await(expr),
                        }
                })
        }
        Stmt::TaskGroup(value) => ui_block_has_await(value),
        Stmt::Unsafe(value) => ui_block_has_await(value),
        Stmt::Function(value) => match &value.body {
            FunctionBody::Block(block) => ui_block_has_await(block),
            FunctionBody::Expr(expr) => ui_expr_has_await(expr),
        },
        Stmt::Task(value) => ui_block_has_await(&value.body),
        Stmt::Struct(_)
        | Stmt::BareField(_)
        | Stmt::Continue(_)
        | Stmt::UiEvent(_)
        | Stmt::UiFor(_)
        | Stmt::UiField(_) => false,
        Stmt::Decl(value) => ui_expr_has_await(&value.value),
    }
}

fn ui_expr_has_await(expr: &Expr) -> bool {
    match expr {
        Expr::Call(call) => {
            ui_expr_has_await(&call.callee)
                || call.args.iter().any(|arg| ui_expr_has_await(&arg.value))
                || call.trailing_block.as_ref().is_some_and(ui_block_has_await)
        }
        Expr::Member(member) => ui_expr_has_await(&member.object),
        Expr::Index(index) => ui_expr_has_await(&index.object) || ui_expr_has_await(&index.index),
        Expr::BinOp(binary) => ui_expr_has_await(&binary.left) || ui_expr_has_await(&binary.right),
        Expr::UnaryOp(unary) => unary.op == UnaryOp::Await || ui_expr_has_await(&unary.operand),
        Expr::Cast(cast) => ui_expr_has_await(&cast.expression),
        Expr::Try(value) => ui_expr_has_await(&value.expr),
        Expr::Range(value) => ui_expr_has_await(&value.start) || ui_expr_has_await(&value.end),
        Expr::StringInterp(value) => value.parts.iter().any(
            |part| matches!(part, InterpPart::Expr(expression) if ui_expr_has_await(expression)),
        ),
        Expr::StructLit(value) => value.fields.iter().any(|field| match field {
            StructField::Named(_, value) => ui_expr_has_await(value),
            StructField::Spread(value) => ui_expr_has_await(value),
        }),
        Expr::ListLit(value) => value.elements.iter().any(ui_expr_has_await),
        Expr::Tuple(values, _) => values.iter().any(ui_expr_has_await),
        Expr::Closure(value) => ui_expr_has_await(&value.body),
        Expr::If(value) => {
            ui_expr_has_await(&value.condition)
                || ui_block_has_await(&value.then_block)
                || value.else_if_clauses.iter().any(|(condition, body)| {
                    ui_expr_has_await(condition) || ui_block_has_await(body)
                })
                || value.else_block.as_ref().is_some_and(ui_block_has_await)
        }
        Expr::Route(value) => {
            ui_expr_has_await(&value.scrutinee)
                || value.arms.iter().any(|arm| {
                    arm.guard.as_ref().is_some_and(ui_expr_has_await)
                        || match &arm.body {
                            MatchBody::Block(body) => ui_block_has_await(body),
                            MatchBody::Expr(expr) => ui_expr_has_await(expr),
                        }
                })
        }
        Expr::Spread(value) => ui_expr_has_await(&value.expr),
        Expr::Literal(_, _) | Expr::Ident(_, _) => false,
    }
}

// ── Local environment ─────────────────────────────────────────────────────────

/// The root binding of an assignment or mutation target, used to enforce
/// `let` versus `var` mutability through fields, indexes and derefs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MutationRoot<'a> {
    Mutable,
    Immutable(&'a str),
    External,
    Temporary,
}

/// A stack-frame-scoped type environment with per-binding mutability.
#[derive(Debug, Clone)]
struct LocalBinding {
    ty: Ty,
    mutable: bool,
}

#[derive(Debug, Clone)]
struct LocalEnv {
    scopes: Vec<HashMap<String, LocalBinding>>,
    pub return_ty: Ty,
}

impl LocalEnv {
    fn new(params: &[(String, Ty)], return_ty: &Ty) -> Self {
        let mut scope = HashMap::new();
        for (name, ty) in params {
            scope.insert(
                name.clone(),
                LocalBinding {
                    ty: ty.clone(),
                    mutable: false,
                },
            );
        }
        LocalEnv {
            scopes: vec![scope],
            return_ty: return_ty.clone(),
        }
    }

    fn child(&self) -> Self {
        let mut child = self.clone();
        child.scopes.push(HashMap::new());
        child
    }

    fn bind(&mut self, name: String, ty: Ty) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name, LocalBinding { ty, mutable: false });
        }
    }

    fn bind_mut(&mut self, name: String, ty: Ty) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name, LocalBinding { ty, mutable: true });
        }
    }

    fn lookup_binding(&self, name: &str) -> Option<&LocalBinding> {
        for scope in self.scopes.iter().rev() {
            if let Some(binding) = scope.get(name) {
                return Some(binding);
            }
        }
        None
    }

    fn is_mutable(&self, name: &str) -> bool {
        self.lookup_binding(name)
            .map(|binding| binding.mutable)
            .unwrap_or(false)
    }

    /// Resolve the root binding of an assignment or mutation target.
    fn mutation_root<'a>(&self, expr: &'a TypedExpr) -> MutationRoot<'a> {
        match &expr.kind {
            TypedExprKind::Ident(name) => match self.lookup_binding(name) {
                Some(binding) if binding.mutable => MutationRoot::Mutable,
                Some(_) => MutationRoot::Immutable(name.as_str()),
                None => MutationRoot::External,
            },
            TypedExprKind::Member { object, .. } | TypedExprKind::Index { object, .. } => {
                self.mutation_root(object)
            }
            TypedExprKind::UnaryOp {
                op: UnaryOp::Deref,
                operand,
            } => {
                if matches!(&operand.ty, Ty::Pointer(_, true) | Ty::Reference(_, true)) {
                    MutationRoot::Mutable
                } else {
                    MutationRoot::External
                }
            }
            TypedExprKind::Cast(expression) => self.mutation_root(expression),
            _ => MutationRoot::Temporary,
        }
    }

    fn lookup(&self, name: &str) -> Option<&Ty> {
        self.lookup_binding(name).map(|binding| &binding.ty)
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests;
