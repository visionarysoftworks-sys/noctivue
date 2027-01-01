//! Typed HIR item definitions — the output of the type checker.
//!
//! Every expression and binding carries a resolved [`Ty`]; every identifier
//! has been confirmed to exist in some scope (or `Ty::Error` has been emitted).

use super::types::{Mode, Ty};
use crate::ast::CaptureMode;
use crate::diagnostics::Span;

// ── Module ────────────────────────────────────────────────────────────────────

/// A type-checked, resolved module.  This is the top-level output of
/// [`crate::typeck::typecheck`].
#[derive(Debug, Clone)]
pub struct Module {
    pub structs: Vec<Struct>,
    pub enums: Vec<Enum>,
    pub traits: Vec<Trait>,
    /// Concrete trait method implementations available to native lowering,
    /// indexed by trait, receiver type, and method name.
    pub trait_impl_methods: Vec<TraitImplMethod>,
    pub constants: Vec<Const>,
    pub statics: Vec<Static>,
    pub functions: Vec<Function>,
    pub ui_models: Vec<UiModel>,
    pub ui_pulses: Vec<UiPulse>,
    pub ui_surfaces: Vec<UiSurface>,
    pub ui_binds: Vec<UiBind>,
    /// Native libraries requested by `#[link(name = "...")]` attributes.
    pub native_link_libraries: Vec<String>,
}

impl Module {
    pub fn empty() -> Self {
        Module {
            structs: Vec::new(),
            enums: Vec::new(),
            traits: Vec::new(),
            trait_impl_methods: Vec::new(),
            constants: Vec::new(),
            statics: Vec::new(),
            functions: Vec::new(),
            ui_models: Vec::new(),
            ui_pulses: Vec::new(),
            ui_surfaces: Vec::new(),
            ui_binds: Vec::new(),
            native_link_libraries: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct TraitImplMethod {
    pub trait_name: String,
    pub receiver_ty: Ty,
    pub method_name: String,
    pub function_name: String,
}

// ── Nominal types ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Struct {
    pub name: String,
    /// `(field_name, field_type)` pairs in declaration order.
    pub fields: Vec<(String, Ty)>,
    pub repr_c: bool,
}

#[derive(Debug, Clone)]
pub struct Enum {
    pub name: String,
    /// `(variant_name, payload_types)` pairs.
    pub variants: Vec<(String, Vec<Ty>)>,
}

#[derive(Debug, Clone)]
pub struct Trait {
    pub name: String,
    /// `(method_name, (params, return_ty))` pairs.
    pub methods: Vec<(String, (Vec<Ty>, Ty))>,
}

#[derive(Debug, Clone)]
pub struct Const {
    pub name: String,
    pub ty: Ty,
    pub value: TypedExpr,
}

#[derive(Debug, Clone)]
pub struct Static {
    pub name: String,
    pub ty: Ty,
    pub value: TypedExpr,
    pub mutable: bool,
}

// ── Functions ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Function {
    pub name: String,
    /// Generic parameters and their trait bounds, retained from the source
    /// declaration for specialization and diagnostics.
    pub generic_params: Vec<crate::ast::GenericParam>,
    pub params: Vec<(String, Ty)>,
    pub return_ty: Ty,
    pub body: Vec<TypedStmt>,
    /// Execution mode: Native (default) or Managed (ARC).
    pub mode: Mode,
    /// True for `task` declarations (Phase 5/M4): calls spawn a
    /// concurrent task instead of executing inline. The interpreter
    /// honors it; NIR lowers tasks as plain functions (synchronous
    /// VM semantics, documented); native backends must refuse task
    /// calls loudly rather than silently running them inline.
    pub is_task: bool,
    /// True for `async shift`; async functions run only when spawned
    /// inside a structured task group.
    pub is_async: bool,
    /// True for imported C-ABI declarations with no native body.
    pub is_extern: bool,
    /// True for source-level exports that are visible as C ABI symbols.
    pub is_exported: bool,
}

#[derive(Debug, Clone)]
pub struct UiModel {
    pub name: String,
    pub fields: Vec<UiModelField>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct UiModelField {
    pub name: String,
    pub ty: Ty,
    pub initial_value: TypedExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct UiPulse {
    pub name: String,
    pub dependencies: Vec<UiPulseDependency>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UiPulseDependency {
    pub model: String,
    pub field: String,
}

#[derive(Debug, Clone)]
pub struct UiSurface {
    pub name: String,
    pub params: Vec<(String, Ty)>,
    pub body: Vec<UiNode>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum UiNode {
    Component {
        name: String,
        properties: Vec<UiProperty>,
        children: Vec<UiNode>,
        events: Vec<UiEvent>,
        span: Span,
    },
    Surface {
        name: String,
        properties: Vec<UiProperty>,
        span: Span,
    },
    For {
        binding: String,
        item_ty: Ty,
        iterable: TypedExpr,
        key: TypedExpr,
        body: Vec<UiNode>,
        span: Span,
    },
}

#[derive(Debug, Clone)]
pub struct UiProperty {
    pub name: String,
    pub ty: Ty,
    pub value: TypedExpr,
    pub coercion: Option<UiValueCoercion>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiValueCoercion {
    IconName,
    AssetRef,
}

impl UiValueCoercion {
    pub fn is_valid(self, value: &str) -> bool {
        match self {
            Self::IconName => {
                let bytes = value.as_bytes();
                if bytes.is_empty() || bytes.len() > 64 || !bytes[0].is_ascii_lowercase() {
                    return false;
                }

                let mut previous_separator = false;
                for (index, byte) in bytes.iter().enumerate() {
                    if byte.is_ascii_lowercase() || byte.is_ascii_digit() {
                        previous_separator = false;
                    } else if matches!(*byte, b'.' | b'-' | b'_')
                        && !previous_separator
                        && index + 1 < bytes.len()
                    {
                        previous_separator = true;
                    } else {
                        return false;
                    }
                }
                true
            }
            Self::AssetRef => {
                !value.is_empty()
                    && !value.starts_with('/')
                    && !value.starts_with('\\')
                    && !value.contains(':')
                    && !value
                        .split(|character| character == '/' || character == '\\')
                        .any(|part| part == "..")
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct UiEvent {
    pub name: String,
    pub parameter: Option<(String, Ty)>,
    pub captures: Vec<UiCapture>,
    pub body: Vec<TypedStmt>,
    pub result_ty: Ty,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct UiCapture {
    pub name: String,
    pub mode: CaptureMode,
    pub ty: Ty,
    pub value: Option<TypedExpr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct UiBind {
    pub surface: String,
    pub model: Option<String>,
    pub arguments: Vec<UiProperty>,
    /// `None` means the provider's default theme (`Theme.Noctivue`).
    pub theme: Option<TypedExpr>,
    pub title: Option<TypedExpr>,
    pub width: Option<TypedExpr>,
    pub height: Option<TypedExpr>,
    pub span: Span,
}

// ── Statements ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct TypedStmt {
    pub kind: TypedStmtKind,
    /// The statement's "type" — generally `Unit` for statements that produce
    /// no value, but used for expression-statements and for diagnostic recovery.
    pub ty: Ty,
    /// Source span of this statement, threaded from the AST. Needed so later
    /// passes (borrow checker, VM-trap diagnostics) can cite a location
    /// without re-deriving one — HIR previously carried none at all.
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum TypedStmtKind {
    /// `let name [: T] = value`
    Let {
        name: String,
        ty: Ty,
        value: TypedExpr,
    },
    /// `var name [: T] = value`
    Var {
        name: String,
        ty: Ty,
        value: TypedExpr,
    },
    /// `name: value` (bare declaration without type annotation)
    Decl {
        name: String,
        ty: Ty,
        value: TypedExpr,
    },
    /// A bare expression statement.
    Expr(TypedExpr),
    /// `return [expr]`
    Return(Option<TypedExpr>),
    /// `name = value` (reassignment)
    Assign {
        target: TypedExpr,
        op: crate::ast::AssignOp,
        value: TypedExpr,
    },
    /// `if … { … } [else { … }]`
    If {
        condition: TypedExpr,
        then_body: Vec<TypedStmt>,
        else_body: Option<Vec<TypedStmt>>,
    },
    /// `while condition { … }`
    While {
        condition: TypedExpr,
        body: Vec<TypedStmt>,
    },
    /// `loop { … }`
    Loop {
        body: Vec<TypedStmt>,
    },
    /// `for binding in iterable { … }`
    For {
        binding: String,
        iterable: TypedExpr,
        body: Vec<TypedStmt>,
    },
    /// `match scrutinee { … }`
    Match {
        scrutinee: TypedExpr,
        arms: Vec<TypedArm>,
    },
    Unsafe(Vec<TypedStmt>),
    /// A structured child-task scope. Every child is joined or cancelled
    /// before the statement exits.
    TaskGroup(Vec<TypedStmt>),
    /// `break [value]` — exits the innermost enclosing loop.
    ///
    /// `value`, if present, is type-checked (so errors inside it are still
    /// caught), evaluated for side effects by lowering, and then discarded:
    /// `while`/`loop`/`for` are statement-position constructs typed
    /// `Ty::Unit` (they are not loop-expressions), so there is no
    /// loop-result slot for a value to flow into. Because discarding is
    /// silent by nature, typeck emits a warning whenever a `break` value
    /// is present (a bare `break` needs no warning — it is fully honored).
    /// `break` outside any loop is a hard `E0205` error, never a silent
    /// drop — see `TypeChecker::check_stmt`'s `Stmt::Break` arm.
    Break(Option<TypedExpr>),
    /// `continue` — jumps to the next iteration of the innermost enclosing
    /// loop (the loop's condition re-check / index increment, not its body
    /// start). Like `break`, rejected with `E0205` outside a loop.
    Continue,
    /// `defer expr` — evaluate in reverse at lexical scope exit.
    Defer(TypedExpr),
}

// ── Match arms ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct TypedArm {
    pub pattern: TypedPattern,
    pub guard: Option<TypedExpr>,
    pub body: Vec<TypedStmt>,
    pub ty: Ty,
    /// Span of the arm (pattern + `=>`/`:` + body), for guard-type-mismatch
    /// diagnostics and future exhaustiveness warnings.
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum TypedPattern {
    Wildcard,
    Ident(String),
    Literal(TypedLit),
    Variant(String, Vec<TypedPattern>),
}

#[derive(Debug, Clone)]
pub enum TypedLit {
    Int(i128),
    Float(f64),
    Bool(bool),
    Char(char),
    String(String),
    Null,
}

// ── Expressions ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct TypedExpr {
    pub kind: TypedExprKind,
    /// The resolved type of this expression.
    pub ty: Ty,
    /// Source span, threaded from the AST. See `TypedStmt::span`.
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TypedCapture {
    pub name: String,
    pub mode: CaptureMode,
    pub source_ty: Ty,
    pub ty: Ty,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum TypedExprKind {
    IntLit(i128),
    FloatLit(f64),
    BoolLit(bool),
    CharLit(char),
    StringLit(String),
    /// `None` literal.
    None,
    /// Nullable raw pointer literal.
    Null,
    /// `Some(expr)` constructor.
    Some(Box<TypedExpr>),
    /// `Ok(expr)` constructor.
    Ok(Box<TypedExpr>),
    /// `Err(expr)` constructor.
    Err(Box<TypedExpr>),
    /// Resolved identifier.
    Ident(String),
    Call {
        callee: Box<TypedExpr>,
        args: Vec<TypedExpr>,
    },
    /// Compile-time layout query over the argument's resolved type.
    LayoutOf {
        ty: Ty,
        alignment: bool,
    },
    BinOp {
        op: crate::ast::BinOp,
        left: Box<TypedExpr>,
        right: Box<TypedExpr>,
    },
    UnaryOp {
        op: crate::ast::UnaryOp,
        operand: Box<TypedExpr>,
    },
    Cast(Box<TypedExpr>),
    Member {
        object: Box<TypedExpr>,
        field: String,
    },
    /// `expr?` — propagates `Result`/`Option` errors.
    Try(Box<TypedExpr>),
    /// `a ?? b` — coalescing for `Option`.
    Coalesce {
        left: Box<TypedExpr>,
        right: Box<TypedExpr>,
    },
    /// String interpolation — always has type `String`.
    StringInterp(Vec<TypedInterpPart>),
    /// Tuple literal.
    Tuple(Vec<TypedExpr>),
    /// List literal `[e1, e2, …]`.
    List(Vec<TypedExpr>),
    /// Index expression `a[i]`.
    Index {
        object: Box<TypedExpr>,
        index: Box<TypedExpr>,
    },
    /// Range expression `a..b` or `a..=b`.
    Range {
        start: Box<TypedExpr>,
        end: Box<TypedExpr>,
        inclusive: bool,
    },
    /// `if cond { e1 } else { e2 }` used as an expression.
    IfExpr {
        condition: Box<TypedExpr>,
        then_expr: Box<TypedExpr>,
        else_expr: Option<Box<TypedExpr>>,
    },
    /// A match expression (when used in expression position).
    MatchExpr {
        scrutinee: Box<TypedExpr>,
        arms: Vec<TypedArm>,
    },
    /// Enum variant constructor, e.g. `Direction::North` (resolved).
    EnumVariant {
        enum_name: String,
        variant: String,
    },
    /// Provider-owned token reference whose member is resolved by the active
    /// UI theme at runtime.
    UiToken {
        family: String,
        name: String,
    },
    /// Payload-bearing enum constructor.
    EnumConstruct {
        enum_name: String,
        variant: String,
        payloads: Vec<TypedExpr>,
    },
    /// Struct literal `Name { field: val, … }`.
    StructLit {
        name: String,
        fields: Vec<(String, TypedExpr)>,
    },
    /// Spread expression `...expr`
    Spread(Box<TypedExpr>),
    /// Closure: `|params| body`
    Closure {
        params: Vec<String>,
        captures: Vec<TypedCapture>,
        legacy_implicit_captures: bool,
        body: Box<TypedExpr>,
    },
}

#[derive(Debug, Clone)]
pub enum TypedInterpPart {
    Literal(String),
    Expr(TypedExpr),
}
