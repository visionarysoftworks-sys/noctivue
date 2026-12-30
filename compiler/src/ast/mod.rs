//! Abstract Syntax Tree (AST) node types for Noctivue.
//!
//! The AST is the output of the parser and the input to the resolver.
//! It is **unresolved** — identifiers are not yet bound to their definitions,
//! and bare declarations (`BareDecl`) have not yet been classified as structs,
//! functions, or components.
//!
//! After name resolution (`resolver`) the AST is annotated and bare declarations
//! are replaced by their classified counterparts. After type checking (`typeck`)
//! the tree is lowered to HIR.
//!
//! ## Three density levels, one AST (ADR-008)
//!
//! Minimal, compact, and expanded surface forms all produce the same AST nodes.
//! The parser never distinguishes between them at the AST level; formatting
//! decisions are entirely the formatter's responsibility.

use crate::diagnostics::Span;

// ── Top-level ────────────────────────────────────────────────────────────────

/// A complete Noctivue source file.
#[derive(Debug, Clone)]
pub struct Program {
    pub imports: Vec<ImportDecl>,
    pub items: Vec<Item>,
}

impl Program {
    /// Returns an empty program (used as a stub before the parser is implemented).
    pub fn empty() -> Self {
        Program {
            imports: Vec::new(),
            items: Vec::new(),
        }
    }
}

/// `import path [as name]`
#[derive(Debug, Clone)]
pub struct ImportDecl {
    pub path: Vec<String>,
    pub alias: Option<String>,
    pub span: Span,
}

/// `export *` — re-export all public items in this file.
#[derive(Debug, Clone)]
pub struct ExportAll {
    pub span: Span,
}

/// `export * except item1, item2, ...` — re-export all except named items.
#[derive(Debug, Clone)]
pub struct ExportAllExcept {
    pub excluded: Vec<String>,
    pub span: Span,
}

// ── Top-level items ───────────────────────────────────────────────────────────

/// A top-level item in a source file.
#[derive(Debug, Clone)]
pub enum Item {
    /// Unclassified colon-block declaration.
    ///
    /// Produced by the parser when a declaration begins with a bare
    /// `Identifier [(params)] [-> Type] :` and has not yet been classified by
    /// the resolver. See COMPILER_ARCHITECTURE.md §4.
    BareDecl(BareDecl),

    /// UI provider declaration roles. These remain distinct until the UI
    /// provider has performed typed expansion.
    UiModel(UiModelDecl),
    UiPulse(FunctionDecl),
    UiSurface(UiSurfaceDecl),
    UiBind(UiBindDecl),

    /// Explicitly-keyworded function declaration (`fn …`).
    Function(FunctionDecl),
    /// Concurrent task declaration (`task …` — Phase 5/M4). Like a
    /// function but invoked by spawning (see `TaskDecl`); never
    /// produced by bare-decl classification.
    Task(TaskDecl),
    /// Explicitly-keyworded struct declaration (`struct …`).
    Struct(StructDecl),
    /// Enum declaration (`enum …`). Always explicit.
    Enum(EnumDecl),
    /// Trait declaration (`trait …`). Always explicit.
    Trait(TraitDecl),
    /// Impl block (`impl …`). Always explicit.
    Impl(ImplBlock),
    /// Type alias declaration (`alias Name: Target`).
    Alias(TypeAliasDecl),
    /// Derive declaration (`derive Serialize|Deserialize for Type:` —
    /// Phase 5/M4, ADR-018). Always explicit; consumed by the resolver,
    /// which expands it to synthesized functions plus a marker impl.
    Derive(DeriveDecl),
    /// Constant declaration (`const …`). Always explicit.
    Const(ConstDecl),
    /// Mutable top-level declaration (`static …`). Always explicit.
    Static(StaticDecl),
    /// Module declaration (`mod …`).
    Mod(ModDecl),
    /// Re-export of imported items (`export import …`).
    ReExport(ImportDecl),
    /// Re-export (`export …`).
    Export(Box<Item>),
    /// A declaration that is public by default in the redesigned syntax.
    Public(Box<Item>),
    /// A module-internal declaration marked with `private`.
    Private(Box<Item>),
    /// Re-export all public items in this file (`export *`).
    ExportAll(ExportAll),
    /// Re-export all public items except specified ones (`export * except ...`).
    ExportAllExcept(ExportAllExcept),
}

// ── Bare declaration (the key Phase 0 node) ───────────────────────────────────

/// An unclassified colon-block declaration.
///
/// The parser emits this for any `Identifier [(params)] [-> Type] :` block that
/// does not start with an explicit declaration keyword. The resolver will
/// classify it as one of:
///
/// - [`StructDecl`] — body is exclusively field declarations.
/// - [`FunctionDecl`] — return type present, or body contains statements.
/// - A component / builder call — body consists of nested calls that resolve to
///   functions or macros rather than types.
///
/// Classification is structural (body shape), never based on naming convention.
/// A cycle in the classification dependencies MUST produce a diagnostic
/// (`"declaration classification cycle"`) rather than a silent guess or
/// infinite recursion (COMPILER_ARCHITECTURE.md §4).
#[derive(Debug, Clone)]
pub struct BareDecl {
    pub name: String,
    pub params: Option<Vec<Param>>,
    pub return_ty: Option<TypeExpr>,
    pub body: Block,
    pub span: Span,
    /// True if this declaration was prefixed with `managed` keyword
    /// (UI-S0: managed mode / ARC runtime)
    pub is_managed: bool,
}

#[derive(Debug, Clone)]
pub struct UiModelDecl {
    pub name: String,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct UiSurfaceDecl {
    pub name: String,
    pub params: Vec<Param>,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct UiBindDecl {
    pub target: Expr,
    pub body: Block,
    pub span: Span,
}

// ── Declarations ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct FunctionDecl {
    pub name: String,
    pub effect: FunctionEffect,
    /// True for the structured-concurrency `async shift` form.
    pub is_async: bool,
    pub generic_params: Vec<GenericParam>,
    pub params: Vec<Param>,
    pub return_ty: Option<TypeExpr>,
    pub body: FunctionBody,
    pub span: Span,
    /// ABI name for declarations imported from foreign code.
    pub extern_abi: Option<String>,
    /// Native library requested by a source-level `#[link(name = "...")]`
    /// attribute on an imported foreign function.
    pub link_name: Option<String>,
    /// True for a definition explicitly exported through the C ABI.
    pub is_c_abi_export: bool,
    /// True if this function was declared with `managed` prefix
    /// (UI-S0: managed mode / ARC runtime)
    pub is_managed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FunctionEffect {
    /// Compatibility form used by declarations outside the redesigned syntax.
    Unspecified,
    /// `derive`: a computation that must not perform observable effects.
    Pure,
    /// `shift`: a computation that may perform observable effects.
    Effectful,
}

/// A concurrent task declaration (`task name(params): block`).
///
/// Explicit form only — never produced by bare-decl classification
/// (which cannot know whether concurrent execution is intended).
/// Bodies are always blocks (a single-expression task body has no
/// distinct spelling need: `task f():` with an expression statement
/// inside covers it). See CONCURRENCY.md §§1–3 and `Item::Task`.
#[derive(Debug, Clone)]
pub struct TaskDecl {
    pub name: String,
    pub params: Vec<Param>,
    pub body: Block,
    pub span: Span,
}

/// A derive declaration (`derive Serialize for User:` — Phase 5/M4,
/// ADR-018). Explicit form only: `trait_name` must be `Serialize` or
/// `Deserialize`, `target` must name a struct. The trailing block is
/// required by the form but must be empty (it reserves room for
/// future per-derive settings without changing the shape).
#[derive(Debug, Clone)]
pub struct DeriveDecl {
    pub trait_name: String,
    pub target: String,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct StructDecl {
    pub name: String,
    pub generic_params: Vec<GenericParam>,
    pub fields: Vec<FieldDecl>,
    pub repr_c: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FieldDecl {
    pub name: String,
    pub ty: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumDecl {
    pub name: String,
    pub generic_params: Vec<GenericParam>,
    pub variants: Vec<EnumVariant>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct EnumVariant {
    pub name: String,
    pub fields: Vec<TypeExpr>,
    /// Optional source labels, aligned with `fields`; `None` denotes a legacy
    /// positional payload field.
    pub field_names: Vec<Option<String>>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TraitDecl {
    pub name: String,
    pub generic_params: Vec<GenericParam>,
    pub members: Vec<FunctionSig>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ImplBlock {
    pub ty: TypeExpr,
    /// `impl Trait for Type` — the trait being implemented.
    pub for_trait: Option<TypeExpr>,
    pub methods: Vec<FunctionDecl>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TypeAliasDecl {
    pub name: String,
    pub generic_params: Vec<GenericParam>,
    pub target: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ConstDecl {
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct StaticDecl {
    pub name: String,
    pub ty: TypeExpr,
    pub value: Expr,
    pub mutable: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ModDecl {
    pub name: String,
    pub items: Vec<Stmt>,
    pub span: Span,
}

// ── Function helpers ─────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Param {
    pub name: String,
    pub ty: TypeExpr,
    pub default: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct FunctionSig {
    pub name: String,
    pub generic_params: Vec<GenericParam>,
    pub params: Vec<Param>,
    pub return_ty: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum FunctionBody {
    Block(Block),
    /// Single-expression body, e.g. `calculate(x: Int) -> Int: x * 2`
    Expr(Expr),
}

// ── Statements & blocks ───────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Block {
    pub stmts: Vec<Stmt>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum Stmt {
    Let(LetStmt),
    Var(VarStmt),
    /// `state name = expr` — UI framework sugar (UI_SPEC.md).
    State(StateStmt),
    Assign(AssignStmt),
    Expr(Expr),
    Return(ReturnStmt),
    Break(BreakStmt),
    Continue(Span),
    /// `defer expr` runs when the current lexical scope exits.
    Defer(DeferStmt),
    If(IfStmt),
    While(WhileStmt),
    Loop(LoopStmt),
    For(ForStmt),
    Match(MatchStmt),
    /// Structured task scope; children are joined or cancelled before exit.
    TaskGroup(Block),
    /// `unsafe:` block; external calls are permitted only within one.
    Unsafe(Block),
    /// Local function definition.
    Function(FunctionDecl),
    /// Local task definition (`task …`).
    Task(TaskDecl),
    /// Local struct definition.
    Struct(StructDecl),
    /// A field-declaration shaped line `name: TypeExpr` inside a BareDecl body.
    /// This is what allows the resolver to detect struct-shaped bodies.
    /// Not a valid statement inside an explicit fn body — the resolver will
    /// emit an error if it appears there.
    BareField(FieldDecl),
    /// A bare declaration `name: expr` without a type annotation.
    Decl(DeclStmt),
    /// A typed UI-provider event block nested under a component call.
    UiEvent(UiEventHandler),
    /// A keyed UI-provider row builder nested under `lazy_column`.
    UiFor(UiForStmt),
    /// An explicitly typed, initialized field in a UI model.
    UiField(UiModelField),
}

#[derive(Debug, Clone)]
pub struct LetStmt {
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct VarStmt {
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct StateStmt {
    pub name: String,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct UiEventHandler {
    pub event: String,
    pub captures: Vec<Capture>,
    pub copy_captures: Vec<UiCopyCapture>,
    pub params: Vec<UiEventParam>,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct UiCopyCapture {
    pub expression: Expr,
    pub name: String,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct UiForStmt {
    pub binding: String,
    pub iterable: Expr,
    pub key: Expr,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct UiModelField {
    pub name: String,
    pub ty: TypeExpr,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct UiEventParam {
    pub name: String,
    pub ty: Option<TypeExpr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct DeclStmt {
    pub name: String,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct AssignStmt {
    pub target: Expr,
    pub op: AssignOp,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssignOp {
    Eq,
    PlusEq,
    MinusEq,
    StarEq,
    SlashEq,
    PercentEq,
    AmpEq,
    PipeEq,
    CaretEq,
    ShlEq,
    ShrEq,
}

#[derive(Debug, Clone)]
pub struct ReturnStmt {
    pub value: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct BreakStmt {
    pub value: Option<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct DeferStmt {
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct IfStmt {
    pub condition: Expr,
    pub then_block: Block,
    pub else_if_clauses: Vec<(Expr, Block)>,
    pub else_block: Option<Block>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct WhileStmt {
    pub condition: Expr,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct LoopStmt {
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct ForStmt {
    pub binding: String,
    pub iterable: Expr,
    pub body: Block,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct MatchStmt {
    pub scrutinee: Expr,
    pub arms: Vec<MatchArm>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct MatchArm {
    pub pattern: Pattern,
    pub guard: Option<Expr>,
    pub body: MatchBody,
    /// True only for the contextual `otherwise` route row.
    pub is_otherwise: bool,
    pub span: Span,
}

/// Value-producing ordered decision: `route value: ...`.
#[derive(Debug, Clone)]
pub struct RouteExpr {
    pub scrutinee: Expr,
    pub arms: Vec<MatchArm>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum MatchBody {
    Block(Block),
    Expr(Expr),
}

// ── Patterns ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum Pattern {
    Wildcard(Span),
    Ident(String, Span),
    Literal(Literal, Span),
    Variant(String, Vec<Pattern>, Span),
    NamedVariant(String, Vec<(String, Pattern)>, Span),
}

// ── Expressions ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum Expr {
    Literal(Literal, Span),
    Ident(String, Span),
    Call(CallExpr),
    Member(MemberExpr),
    Index(IndexExpr),
    BinOp(BinOpExpr),
    UnaryOp(UnaryOpExpr),
    Cast(CastExpr),
    Try(TryExpr),
    Range(RangeExpr),
    StringInterp(StringInterpExpr),
    /// Struct literal: `User { id: 1, name: "Alice" }`
    /// Supports spread: `User { ...base, name: "Bob" }`
    StructLit(StructLitExpr),
    /// List literal: `[a, b, c]`
    ListLit(ListLitExpr),
    /// Tuple literal: `(a, b, c)`.
    Tuple(Vec<Expr>, Span),
    /// Closure: `|params| body`
    Closure(ClosureExpr),
    /// Conditional expression: `if condition: then else: ...`
    If(Box<IfStmt>),
    /// Exhaustive, ordered value-producing route.
    Route(Box<RouteExpr>),
    /// Spread expression: `...expr`
    Spread(SpreadExpr),
}

impl Expr {
    pub fn span(&self) -> Span {
        match self {
            Expr::Literal(_, s) | Expr::Ident(_, s) => s.clone(),
            Expr::Call(e) => e.span.clone(),
            Expr::Member(e) => e.span.clone(),
            Expr::Index(e) => e.span.clone(),
            Expr::BinOp(e) => e.span.clone(),
            Expr::UnaryOp(e) => e.span.clone(),
            Expr::Cast(e) => e.span.clone(),
            Expr::Try(e) => e.span.clone(),
            Expr::Range(e) => e.span.clone(),
            Expr::StringInterp(e) => e.span.clone(),
            Expr::StructLit(e) => e.span.clone(),
            Expr::ListLit(e) => e.span.clone(),
            Expr::Tuple(_, s) => s.clone(),
            Expr::Closure(e) => e.span.clone(),
            Expr::If(e) => e.span.clone(),
            Expr::Route(e) => e.span.clone(),
            Expr::Spread(e) => e.span.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CallExpr {
    pub callee: Box<Expr>,
    pub args: Vec<Arg>,
    /// Optional trailing block, e.g. `button("Save"): save()`.
    pub trailing_block: Option<Block>,
    pub span: Span,
}

/// Struct literal: `User { id: 1, name: "Alice" }`
#[derive(Debug, Clone)]
pub struct StructLitExpr {
    pub name: String,
    pub fields: Vec<StructField>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum StructField {
    /// Normal field: `name: value`
    Named(String, Expr),
    /// Spread field: `...expr`
    Spread(Box<Expr>),
}

/// List literal: `[a, b, c]`
#[derive(Debug, Clone)]
pub struct ListLitExpr {
    pub elements: Vec<Expr>,
    pub span: Span,
}

/// Spread expression: `...expr`
#[derive(Debug, Clone)]
pub struct SpreadExpr {
    pub expr: Box<Expr>,
    pub span: Span,
}

/// Closure: `\params => body`
#[derive(Debug, Clone)]
pub struct ClosureExpr {
    pub captures: Vec<Capture>,
    /// Preserve legacy bar-closure capture behavior until source migration.
    pub legacy_implicit_captures: bool,
    pub params: Vec<String>,
    pub param_mutability: Vec<bool>,
    /// Optional type annotation per parameter.
    /// Present entries are aligned with `params`.
    pub param_types: Vec<Option<TypeExpr>>,
    pub body: Box<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureMode {
    Value,
    Shared,
    Mutable,
}

#[derive(Debug, Clone)]
pub struct Capture {
    pub name: String,
    pub mode: CaptureMode,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct Arg {
    /// Named argument label, e.g. `title: "…"`.
    pub label: Option<String>,
    pub value: Expr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct MemberExpr {
    pub object: Box<Expr>,
    pub field: String,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct IndexExpr {
    pub object: Box<Expr>,
    pub index: Box<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct BinOpExpr {
    pub op: BinOp,
    pub left: Box<Expr>,
    pub right: Box<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Range,
    RangeInclusive,
    Coalesce,
}

#[derive(Debug, Clone)]
pub struct UnaryOpExpr {
    pub op: UnaryOp,
    pub operand: Box<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    Not,
    BitNot,
    Await,
    Spawn,
    AddressOf,
    AddressOfMut,
    RawAddressOf,
    RawAddressOfMut,
    Deref,
}

#[derive(Debug, Clone)]
pub struct CastExpr {
    pub expression: Box<Expr>,
    pub target: TypeExpr,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct TryExpr {
    pub expr: Box<Expr>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct RangeExpr {
    pub start: Box<Expr>,
    pub end: Box<Expr>,
    pub inclusive: bool,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct StringInterpExpr {
    /// Alternating string segments and interpolated expressions.
    pub parts: Vec<InterpPart>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum InterpPart {
    Literal(String),
    Expr(Expr),
}

// ── Literals ─────────────────────────────────────────────────────────────────

/// A literal value as it appears in source (LANGUAGE_SPEC.md §5).
#[derive(Debug, Clone)]
pub enum Literal {
    Int(i128),
    Float(f64),
    Bool(bool),
    Char(char),
    String(String),
    Null,
}

// ── Types ─────────────────────────────────────────────────────────────────────

/// A type expression as it appears in source (SYNTAX.md §10, `type_expr`).
#[derive(Debug, Clone)]
pub enum TypeExpr {
    /// Named type, e.g. `Int`, `User`, `Option<T>`.
    Named(String, Vec<TypeExpr>, Span),
    /// Tuple type, e.g. `(Int, String)`.
    Tuple(Vec<TypeExpr>, Span),
    /// Collection type `[T]` (TYPE_SYSTEM.md §8).
    Collection(Box<TypeExpr>, Span),
    /// Fixed-size array `[T; N]`.
    FixedArray(Box<TypeExpr>, usize, Span),
    /// Function type `(A, B) -> C`.
    Function(Vec<TypeExpr>, Box<TypeExpr>, Span),
    /// C ABI function pointer type `extern "C" fn(A, B) -> C`.
    CFunction(Vec<TypeExpr>, Box<TypeExpr>, Span),
    /// Raw pointer type `*const T` or `*mut T`.
    /// The `bool` is `true` for `*mut`, `false` for `*const`.
    Pointer(Box<TypeExpr>, bool, Span),
    /// Safe borrow type `&T` or `&mut T`.
    Reference(Box<TypeExpr>, bool, Span),
}

impl TypeExpr {
    pub fn span(&self) -> Span {
        match self {
            TypeExpr::Named(_, _, s) => s.clone(),
            TypeExpr::Pointer(_, _, s) => s.clone(),
            TypeExpr::Reference(_, _, s) => s.clone(),
            TypeExpr::Tuple(_, s) => s.clone(),
            TypeExpr::Collection(_, s) => s.clone(),
            TypeExpr::FixedArray(_, _, s) => s.clone(),
            TypeExpr::Function(_, _, s) => s.clone(),
            TypeExpr::CFunction(_, _, s) => s.clone(),
        }
    }
}

/// Convert a TypeExpr to a human-readable string (for diagnostics, hover, etc.)
pub fn type_expr_to_string(ty: &TypeExpr) -> String {
    match ty {
        TypeExpr::Named(name, args, _) => {
            if args.is_empty() {
                name.clone()
            } else {
                let arg_strs: Vec<String> = args.iter().map(type_expr_to_string).collect();
                format!("{}[{}]", name, arg_strs.join(", "))
            }
        }
        TypeExpr::Pointer(inner, is_mut, _) => format!(
            "*{} {}",
            if *is_mut { "mut" } else { "const" },
            type_expr_to_string(inner)
        ),
        TypeExpr::Reference(inner, is_mut, _) => format!(
            "&{}{}",
            if *is_mut { "mut " } else { "" },
            type_expr_to_string(inner)
        ),
        TypeExpr::Tuple(elems, _) => {
            let parts: Vec<String> = elems.iter().map(type_expr_to_string).collect();
            format!("({})", parts.join(", "))
        }
        TypeExpr::Collection(inner, _) => {
            format!("[{}]", type_expr_to_string(inner))
        }
        TypeExpr::FixedArray(inner, len, _) => {
            format!("[{}; {}]", type_expr_to_string(inner), len)
        }
        TypeExpr::Function(params, ret, _) => {
            let param_strs: Vec<String> = params.iter().map(type_expr_to_string).collect();
            format!(
                "({}) -> {}",
                param_strs.join(", "),
                type_expr_to_string(ret)
            )
        }
        TypeExpr::CFunction(params, ret, _) => {
            let param_strs: Vec<String> = params.iter().map(type_expr_to_string).collect();
            format!(
                "extern \"C\" fn({}) -> {}",
                param_strs.join(", "),
                type_expr_to_string(ret)
            )
        }
    }
}

// ── Generics ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct GenericParam {
    pub name: String,
    pub bounds: Vec<String>,
    pub span: Span,
}
