//! The official Noctivue linter.
//!
//! Rules run pre-typeck on the parsed `Program` (no type information is
//! needed). Parse errors never block the rules: the parser returns a partial
//! tree, and reporting syntax is the diagnostics pass's job.
//!
//! Default-on rules enforce things the grammar cannot; style rules are
//! default-off (DECISIONS.md Issue 7) and run only when requested. [`RULES`]
//! is the machine-readable registry - codes, names, defaults and one-line
//! descriptions - for the CLI, docs and editors.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use compiler::analysis::doc_comment_for;
use compiler::ast::{
    Block, Expr, FunctionBody, FunctionDecl, ImportDecl, Item, MatchBody, Pattern, Program,
    RouteExpr, Stmt, TypeExpr,
};

/// One lint rule's identity and default state.
pub struct Rule {
    /// Stable code, e.g. `L-001`.
    pub code: &'static str,
    /// Short kebab-case name.
    pub name: &'static str,
    /// Whether the rule runs without `--style`.
    pub default_on: bool,
    /// One-line description.
    pub description: &'static str,
}

/// The rule registry, in code order.
pub const RULES: &[Rule] = &[
    Rule {
        code: "L-001",
        name: "route-row-binding",
        default_on: true,
        description: "a non-final bare-ident route row naming a visible state variant is a catch-all binding, not a variant test",
    },
    Rule {
        code: "L-002",
        name: "unused-import",
        default_on: true,
        description: "a top-level import binding is never referenced",
    },
    Rule {
        code: "L-003",
        name: "missing-docs",
        default_on: false,
        description: "a public item is missing consecutive `///` doc comments",
    },
    Rule {
        code: "L-004",
        name: "import-style",
        default_on: false,
        description: "3+ item imports from one module - prefer a whole-module import",
    },
    Rule {
        code: "L-005",
        name: "error-convention",
        default_on: false,
        description: "a fallible function returns an ad-hoc error type instead of Result<T, String> or Result<T, ErrorInfo>",
    },
];

/// The rule registry.
pub fn rules() -> &'static [Rule] {
    RULES
}

/// Options for one lint run.
pub struct LintOptions {
    /// Also run the default-off style rules (L-003, L-004, L-005).
    pub include_style: bool,
    /// Package roots for resolving imports (content store + path deps).
    pub package_roots: Vec<PathBuf>,
}

impl LintOptions {
    /// Default-on rules only, no extra package roots.
    pub fn new() -> Self {
        LintOptions {
            include_style: false,
            package_roots: Vec::new(),
        }
    }
}

impl Default for LintOptions {
    fn default() -> Self {
        Self::new()
    }
}

/// Parse `source` (lex+parse only - all rules run pre-typeck by
/// design) and return all warnings. Parse errors never block the
/// rules (the parser returns a partial tree; reporting syntax is
/// `diagnostics`' job, not lint's). L-003, L-004, and L-005 run only when
/// `options.include_style` is set (default-off style rules).
pub fn lint_file(path: &str, source: &str, options: &LintOptions) -> Vec<Warning> {
    let mut sink = compiler::diagnostics::DiagnosticSink::new();
    let tokens = compiler::lexer::lex(source, &mut sink);
    let program = compiler::parser::parse(&tokens, &mut sink);

    let mut out = Vec::new();
    let variants = collect_variant_names(&program);
    check_program(&program, &variants, source, &mut out);
    check_unused_imports(
        &program,
        source,
        &graph_import_exports(path, &program, &options.package_roots),
        &mut out,
    );
    if options.include_style {
        check_missing_docs(&program, source, &mut out);
        check_import_style(&program, source, &mut out);
        check_error_convention(&program, source, &mut out);
    }
    // Stable order: by line, then rule id on ties.
    out.sort_by(|a, b| (a.line, a.rule).cmp(&(b.line, b.rule)));
    out
}

/// One lint warning.
pub struct Warning {
    /// The rule code, e.g. `L-001`.
    pub rule: &'static str,
    /// 1-based source line.
    pub line: usize,
    /// Full human message (already prefixed with `warning[<rule>]:`).
    pub message: String,
    /// Extra note/help lines for the docket.
    pub details: Vec<String>,
    /// Machine-applicable autofix, when the rule has one.
    pub fix: Option<Fix>,
}

/// A source-level edit: replace bytes [start, end) with `replacement`.
pub struct Fix {
    /// First byte replaced.
    pub start: usize,
    /// One past the last byte replaced.
    pub end: usize,
    /// Replacement text.
    pub replacement: String,
}
fn warn_l001(name: &str, replacement: &str, line: usize, span_start: usize) -> Warning {
    Warning {
        rule: "L-001",
        line,
        message: format!(
            "warning[L-001]: `{name}` here is a binding that matches everything, not a test for the `{name}` variant"
        ),
        details: vec![
            "  = note: arms below this one are unreachable".to_string(),
            format!("  = help: qualify the variant in this route row as `{replacement}:`"),
        ],
        fix: Some(Fix {
            start: span_start,
            end: span_start + name.len(),
            replacement: replacement.to_string(),
        }),
    }
}

fn warn_l002(name: &str, line: usize) -> Warning {
    Warning {
        rule: "L-002",
        line,
        message: format!("warning[L-002]: unused import `{name}`"),
        details: vec![
            format!("  = note: `{name}` is never referenced in this file"),
            "  = help: remove the import or use it".to_string(),
        ],
        fix: None,
    }
}

fn warn_l003(kind: &str, name: &str, line: usize) -> Warning {
    Warning {
        rule: "L-003",
        line,
        message: format!("warning[L-003]: public {kind} `{name}` is missing documentation"),
        details: vec![
            "  = note: public items should carry consecutive `///` doc comments".to_string(),
            "  = help: add `/// ...` lines directly above the item".to_string(),
        ],
        fix: None,
    }
}

/// Visible state variant names and their declaring states, plus the
/// four prelude constructors.
fn collect_variant_names(program: &Program) -> HashMap<String, Vec<String>> {
    let mut variants: HashMap<String, Vec<String>> = ["Some", "Ok", "Err", "None"]
        .iter()
        .map(|name| (name.to_string(), Vec::new()))
        .collect();
    for item in &program.items {
        collect_item_variants(item, &mut variants);
    }
    variants
}

fn collect_item_variants(item: &Item, variants: &mut HashMap<String, Vec<String>>) {
    match item {
        Item::Enum(state) => {
            for variant in &state.variants {
                variants
                    .entry(variant.name.clone())
                    .or_default()
                    .push(state.name.clone());
            }
        }
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => {
            collect_item_variants(inner, variants);
        }
        _ => {}
    }
}

fn line_of(source: &str, offset: usize) -> usize {
    source[..offset.min(source.len())].matches('\n').count() + 1
}

fn check_program(
    program: &Program,
    variants: &HashMap<String, Vec<String>>,
    source: &str,
    out: &mut Vec<Warning>,
) {
    for item in &program.items {
        check_item(item, variants, source, out);
    }
}

fn check_item(
    item: &Item,
    variants: &HashMap<String, Vec<String>>,
    source: &str,
    out: &mut Vec<Warning>,
) {
    match item {
        Item::Function(f) => check_function(f, variants, source, out),
        Item::UiPulse(f) => check_function(f, variants, source, out),
        Item::UiModel(model) => check_block(&model.body, variants, source, out),
        Item::UiSurface(surface) => check_block(&surface.body, variants, source, out),
        Item::UiBind(binding) => check_block(&binding.body, variants, source, out),
        Item::Task(t) => check_block(&t.body, variants, source, out),
        Item::BareDecl(b) => check_block(&b.body, variants, source, out),
        Item::Impl(ib) => {
            for m in &ib.methods {
                check_function(m, variants, source, out);
            }
        }
        Item::Mod(m) => check_stmts(&m.items, variants, source, out),
        Item::Const(decl) => check_expr(&decl.value, variants, source, out),
        Item::Static(decl) => check_expr(&decl.value, variants, source, out),
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => {
            check_item(inner, variants, source, out)
        }
        // `export *` re-exports names this file already declares, and
        // those declarations are linted by their own `Item::Export`
        // arms above, so there is nothing extra to walk. Stated
        // explicitly rather than left to `_ => {}` so a future change
        // to the form's meaning has to confront this. A bogus name in
        // `export * except x` is not this pass's job: the module
        // graph reports it loudly as E0110.
        Item::ExportAll(_) | Item::ExportAllExcept(_) => {}
        _ => {}
    }
}

fn check_function(
    f: &FunctionDecl,
    variants: &HashMap<String, Vec<String>>,
    source: &str,
    out: &mut Vec<Warning>,
) {
    match &f.body {
        FunctionBody::Block(b) => check_block(b, variants, source, out),
        FunctionBody::Expr(expr) => check_expr(expr, variants, source, out),
    }
}

fn check_block(
    block: &Block,
    variants: &HashMap<String, Vec<String>>,
    source: &str,
    out: &mut Vec<Warning>,
) {
    check_stmts(&block.stmts, variants, source, out);
}

fn check_stmts(
    stmts: &[Stmt],
    variants: &HashMap<String, Vec<String>>,
    source: &str,
    out: &mut Vec<Warning>,
) {
    for stmt in stmts {
        match stmt {
            Stmt::Let(decl) => check_expr(&decl.value, variants, source, out),
            Stmt::Var(decl) => check_expr(&decl.value, variants, source, out),
            Stmt::State(decl) => check_expr(&decl.value, variants, source, out),
            Stmt::Assign(decl) => {
                check_expr(&decl.target, variants, source, out);
                check_expr(&decl.value, variants, source, out);
            }
            Stmt::Expr(expr) => check_expr(expr, variants, source, out),
            Stmt::Return(decl) => {
                if let Some(value) = &decl.value {
                    check_expr(value, variants, source, out);
                }
            }
            Stmt::Break(decl) => {
                if let Some(value) = &decl.value {
                    check_expr(value, variants, source, out);
                }
            }
            Stmt::Defer(decl) => check_expr(&decl.value, variants, source, out),
            Stmt::Match(decl) => {
                check_expr(&decl.scrutinee, variants, source, out);
                for arm in &decl.arms {
                    if let Some(guard) = &arm.guard {
                        check_expr(guard, variants, source, out);
                    }
                    match &arm.body {
                        MatchBody::Block(block) => check_block(block, variants, source, out),
                        MatchBody::Expr(expr) => check_expr(expr, variants, source, out),
                    }
                }
            }
            Stmt::If(i) => {
                check_expr(&i.condition, variants, source, out);
                check_block(&i.then_block, variants, source, out);
                for (condition, b) in &i.else_if_clauses {
                    check_expr(condition, variants, source, out);
                    check_block(b, variants, source, out);
                }
                if let Some(b) = &i.else_block {
                    check_block(b, variants, source, out);
                }
            }
            Stmt::While(w) => {
                check_expr(&w.condition, variants, source, out);
                check_block(&w.body, variants, source, out);
            }
            Stmt::Loop(l) => check_block(&l.body, variants, source, out),
            Stmt::For(f) => {
                check_expr(&f.iterable, variants, source, out);
                check_block(&f.body, variants, source, out);
            }
            Stmt::UiFor(f) => {
                check_expr(&f.iterable, variants, source, out);
                check_expr(&f.key, variants, source, out);
                check_block(&f.body, variants, source, out);
            }
            Stmt::TaskGroup(block) | Stmt::Unsafe(block) => {
                check_block(block, variants, source, out)
            }
            Stmt::Function(f) => check_function(f, variants, source, out),
            Stmt::Task(t) => check_block(&t.body, variants, source, out),
            Stmt::UiEvent(handler) => {
                for capture in &handler.copy_captures {
                    check_expr(&capture.expression, variants, source, out);
                }
                check_block(&handler.body, variants, source, out);
            }
            Stmt::UiField(field) => check_expr(&field.value, variants, source, out),
            Stmt::Decl(decl) => check_expr(&decl.value, variants, source, out),
            _ => {}
        }
    }
}

fn check_expr(
    expr: &Expr,
    variants: &HashMap<String, Vec<String>>,
    source: &str,
    out: &mut Vec<Warning>,
) {
    match expr {
        Expr::Call(call) => {
            check_expr(&call.callee, variants, source, out);
            for arg in &call.args {
                check_expr(&arg.value, variants, source, out);
            }
            if let Some(block) = &call.trailing_block {
                check_block(block, variants, source, out);
            }
        }
        Expr::Member(member) => check_expr(&member.object, variants, source, out),
        Expr::Index(index) => {
            check_expr(&index.object, variants, source, out);
            check_expr(&index.index, variants, source, out);
        }
        Expr::BinOp(binary) => {
            check_expr(&binary.left, variants, source, out);
            check_expr(&binary.right, variants, source, out);
        }
        Expr::UnaryOp(unary) => check_expr(&unary.operand, variants, source, out),
        Expr::Cast(cast) => check_expr(&cast.expression, variants, source, out),
        Expr::Try(try_expr) => check_expr(&try_expr.expr, variants, source, out),
        Expr::Range(range) => {
            check_expr(&range.start, variants, source, out);
            check_expr(&range.end, variants, source, out);
        }
        Expr::StringInterp(interp) => {
            for part in &interp.parts {
                if let compiler::ast::InterpPart::Expr(expr) = part {
                    check_expr(expr, variants, source, out);
                }
            }
        }
        Expr::StructLit(lit) => {
            for field in &lit.fields {
                match field {
                    compiler::ast::StructField::Named(_, value) => {
                        check_expr(value, variants, source, out)
                    }
                    compiler::ast::StructField::Spread(value) => {
                        check_expr(value, variants, source, out)
                    }
                }
            }
        }
        Expr::ListLit(list) => {
            for element in &list.elements {
                check_expr(element, variants, source, out);
            }
        }
        Expr::Tuple(elements, _) => {
            for element in elements {
                check_expr(element, variants, source, out);
            }
        }
        Expr::Closure(closure) => check_expr(&closure.body, variants, source, out),
        Expr::If(decl) => {
            check_expr(&decl.condition, variants, source, out);
            check_block(&decl.then_block, variants, source, out);
            for (condition, block) in &decl.else_if_clauses {
                check_expr(condition, variants, source, out);
                check_block(block, variants, source, out);
            }
            if let Some(block) = &decl.else_block {
                check_block(block, variants, source, out);
            }
        }
        Expr::Route(route) => check_route(route, variants, source, out),
        Expr::Spread(spread) => check_expr(&spread.expr, variants, source, out),
        Expr::Literal(_, _) | Expr::Ident(_, _) => {}
    }
}

fn check_route(
    route: &RouteExpr,
    variants: &HashMap<String, Vec<String>>,
    source: &str,
    out: &mut Vec<Warning>,
) {
    check_expr(&route.scrutinee, variants, source, out);
    let last = route.arms.len().saturating_sub(1);
    for (i, arm) in route.arms.iter().enumerate() {
        // A bare identifier naming a visible variant binds every value;
        // use a qualified variant path for a test instead.
        if i < last {
            if let Pattern::Ident(name, span) = &arm.pattern {
                if let Some(owners) = variants.get(name) {
                    let replacement = match owners.as_slice() {
                        [owner] => Some(format!("{owner}.{name}")),
                        [] => Some(format!("{name}()")),
                        _ => None,
                    };
                    if let Some(replacement) = replacement {
                        out.push(warn_l001(
                            name,
                            &replacement,
                            line_of(source, span.start),
                            span.start,
                        ));
                    }
                }
            }
        }
        if let Some(guard) = &arm.guard {
            check_expr(guard, variants, source, out);
        }
        match &arm.body {
            MatchBody::Block(block) => check_block(block, variants, source, out),
            MatchBody::Expr(expr) => check_expr(expr, variants, source, out),
        }
    }
}

// ── L-002: unused imports ─────────────────────────────────────────────────────

/// Warn on top-level imports whose bound name never appears in a
/// reference position. Reference positions are expression idents
/// (including callee and member-base positions), type-expression
/// names, struct-literal type names, and generic bounds. NOT
/// references: patterns (they bind), member-field names, argument
/// labels, and declarations. Shadowing errs toward silence.
/// Local name an import binds: an explicit alias wins, otherwise the last
/// path segment with the built-in `@` marker stripped (`import @ui` binds
/// `ui`, not `@ui`).
fn import_binding_name(import: &ImportDecl) -> Option<String> {
    if let Some(alias) = &import.alias {
        return Some(alias.clone());
    }
    let last = import.path.last()?;
    Some(last.strip_prefix('@').unwrap_or(last).to_string())
}

/// Record a possibly qualified reference name. Qualified paths such as
/// `ui::widget::Widget` also reference their root binding (`ui`).
fn insert_ref_name(refs: &mut HashSet<String>, name: &str) {
    refs.insert(name.to_string());
    if let Some((root, _)) = name.split_once("::") {
        if !root.is_empty() {
            refs.insert(root.to_string());
        }
    }
}

fn check_unused_imports(
    program: &Program,
    source: &str,
    import_exports: &[Vec<String>],
    out: &mut Vec<Warning>,
) {
    if program.imports.is_empty() {
        return;
    }
    let mut refs: HashSet<String> = HashSet::new();
    for item in &program.items {
        collect_item_refs(item, &mut refs);
    }
    for (import, exports) in program.imports.iter().zip(import_exports.iter()) {
        let Some(bound) = import_binding_name(import) else {
            continue;
        };
        if bound.is_empty() || bound == "_" {
            continue;
        }
        if refs.contains(&bound) {
            continue;
        }
        // Flattened module imports (`import m` with no alias) expose
        // the target's exports directly: any referenced export marks
        // the import used, so working imports are never flagged.
        if exports.iter().any(|e| refs.contains(e)) {
            continue;
        }
        out.push(warn_l002(&bound, line_of(source, import.span.start)));
    }
}

/// Resolve each import of `program` against the on-disk module graph
/// rooted at `path`, returning the target file's exported item names
/// per import (empty when unresolvable — the textual check above
/// then applies unchanged). Import errors stay the compiler's job;
/// lint only borrows resolution info.
fn graph_import_exports(
    path: &str,
    program: &Program,
    package_roots: &[PathBuf],
) -> Vec<Vec<String>> {
    let empty: Vec<Vec<String>> = program.imports.iter().map(|_| Vec::new()).collect();
    let canonical = match Path::new(path).canonicalize() {
        Ok(p) => p,
        Err(_) => return empty,
    };
    let graph = match compiler::modules::ModuleGraph::load_with(
        std::slice::from_ref(&canonical),
        package_roots,
    ) {
        Ok(g) => g,
        Err(_) => return empty,
    };
    let Some(importer) = graph.files.iter().find(|f| f.path == canonical) else {
        return empty;
    };
    program
        .imports
        .iter()
        .map(|import| {
            graph
                .resolve_import_decl(importer, import)
                .map(|(target, _)| graph.exported_names(&target))
                .unwrap_or_default()
        })
        .collect()
}

fn collect_item_refs(item: &Item, refs: &mut HashSet<String>) {
    match item {
        Item::Function(f) => {
            for p in &f.params {
                collect_type_refs(&p.ty, refs);
                if let Some(v) = &p.default {
                    collect_expr_refs(v, refs);
                }
            }
            if let Some(t) = &f.return_ty {
                collect_type_refs(t, refs);
            }
            for g in &f.generic_params {
                for bound in &g.bounds {
                    insert_ref_name(refs, bound);
                }
            }
            match &f.body {
                FunctionBody::Block(b) => collect_block_refs(b, refs),
                FunctionBody::Expr(e) => collect_expr_refs(e, refs),
            }
        }
        Item::Task(t) => {
            for p in &t.params {
                collect_type_refs(&p.ty, refs);
                if let Some(v) = &p.default {
                    collect_expr_refs(v, refs);
                }
            }
            collect_block_refs(&t.body, refs);
        }
        // Derive decls name a trait + type only — no references to
        // collect (expansion happens in the resolver, past lint).
        Item::Derive(_) => {}
        Item::BareDecl(b) => collect_block_refs(&b.body, refs),
        Item::UiModel(model) => collect_block_refs(&model.body, refs),
        Item::UiPulse(pulse) => {
            collect_item_refs(&Item::Function(pulse.clone()), refs);
        }
        Item::UiSurface(surface) => {
            for param in &surface.params {
                collect_type_refs(&param.ty, refs);
                if let Some(value) = &param.default {
                    collect_expr_refs(value, refs);
                }
            }
            collect_block_refs(&surface.body, refs);
        }
        Item::UiBind(binding) => {
            collect_expr_refs(&binding.target, refs);
            collect_block_refs(&binding.body, refs);
        }
        Item::Struct(s) => {
            for _ in &s.generic_params {}
            for f in &s.fields {
                collect_type_refs(&f.ty, refs);
            }
        }
        Item::Enum(e) => {
            for v in &e.variants {
                for t in &v.fields {
                    collect_type_refs(t, refs);
                }
            }
        }
        Item::Trait(t) => {
            for m in &t.members {
                for p in &m.params {
                    collect_type_refs(&p.ty, refs);
                }
                if let Some(r) = &m.return_ty {
                    collect_type_refs(r, refs);
                }
            }
        }
        Item::Impl(ib) => {
            if let Some(t) = &ib.for_trait {
                collect_type_refs(t, refs);
            }
            for m in &ib.methods {
                collect_item_refs(&Item::Function(m.clone()), refs);
            }
        }
        Item::Alias(alias) => collect_type_refs(&alias.target, refs),
        Item::Const(c) => {
            if let Some(ty) = &c.ty {
                collect_type_refs(ty, refs);
            }
            collect_expr_refs(&c.value, refs);
        }
        Item::Static(s) => {
            collect_type_refs(&s.ty, refs);
            collect_expr_refs(&s.value, refs);
        }
        Item::Mod(m) => {
            for s in &m.items {
                collect_stmt_refs(s, refs);
            }
        }
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => {
            collect_item_refs(inner, refs)
        }
        Item::ExportAll(_) => {}
        Item::ExportAllExcept(_) => {}
        Item::ReExport(_) => {} // ReExport wraps ImportDecl, not an Item
    }
}

fn collect_block_refs(block: &Block, refs: &mut HashSet<String>) {
    for s in &block.stmts {
        collect_stmt_refs(s, refs);
    }
}

fn collect_stmt_refs(stmt: &Stmt, refs: &mut HashSet<String>) {
    use compiler::ast::MatchBody;
    match stmt {
        Stmt::Let(l) => {
            if let Some(t) = &l.ty {
                collect_type_refs(t, refs);
            }
            collect_expr_refs(&l.value, refs);
        }
        Stmt::Var(v) => {
            if let Some(t) = &v.ty {
                collect_type_refs(t, refs);
            }
            collect_expr_refs(&v.value, refs);
        }
        Stmt::State(s) => collect_expr_refs(&s.value, refs),
        Stmt::Assign(a) => {
            collect_expr_refs(&a.target, refs);
            collect_expr_refs(&a.value, refs);
        }
        Stmt::Expr(e) => collect_expr_refs(e, refs),
        Stmt::Return(r) => {
            if let Some(v) = &r.value {
                collect_expr_refs(v, refs);
            }
        }
        Stmt::Break(b) => {
            if let Some(v) = &b.value {
                collect_expr_refs(v, refs);
            }
        }
        Stmt::Continue(_) => {}
        Stmt::Defer(d) => collect_expr_refs(&d.value, refs),
        Stmt::If(i) => {
            collect_expr_refs(&i.condition, refs);
            collect_block_refs(&i.then_block, refs);
            for (c, b) in &i.else_if_clauses {
                collect_expr_refs(c, refs);
                collect_block_refs(b, refs);
            }
            if let Some(b) = &i.else_block {
                collect_block_refs(b, refs);
            }
        }
        Stmt::While(w) => {
            collect_expr_refs(&w.condition, refs);
            collect_block_refs(&w.body, refs);
        }
        Stmt::Loop(l) => collect_block_refs(&l.body, refs),
        Stmt::For(f) => {
            collect_expr_refs(&f.iterable, refs);
            collect_block_refs(&f.body, refs);
        }
        Stmt::UiFor(f) => {
            collect_expr_refs(&f.iterable, refs);
            collect_expr_refs(&f.key, refs);
            collect_block_refs(&f.body, refs);
        }
        Stmt::Match(m) => {
            collect_expr_refs(&m.scrutinee, refs);
            for arm in &m.arms {
                if let Some(g) = &arm.guard {
                    collect_expr_refs(g, refs);
                }
                match &arm.body {
                    MatchBody::Block(b) => collect_block_refs(b, refs),
                    MatchBody::Expr(e) => collect_expr_refs(e, refs),
                }
            }
        }
        Stmt::Unsafe(block) | Stmt::TaskGroup(block) => collect_block_refs(block, refs),
        Stmt::Function(f) => collect_item_refs(&Item::Function(f.clone()), refs),
        Stmt::Task(t) => collect_item_refs(&Item::Task(t.clone()), refs),
        Stmt::Struct(s) => collect_item_refs(&Item::Struct(s.clone()), refs),
        Stmt::BareField(f) => collect_type_refs(&f.ty, refs),
        Stmt::Decl(d) => collect_expr_refs(&d.value, refs),
        Stmt::UiField(field) => {
            collect_type_refs(&field.ty, refs);
            collect_expr_refs(&field.value, refs);
        }
        Stmt::UiEvent(handler) => {
            for capture in &handler.copy_captures {
                collect_expr_refs(&capture.expression, refs);
            }
            for param in &handler.params {
                if let Some(ty) = &param.ty {
                    collect_type_refs(ty, refs);
                }
            }
            collect_block_refs(&handler.body, refs);
        }
    }
}

fn collect_expr_refs(expr: &Expr, refs: &mut HashSet<String>) {
    use compiler::ast::{InterpPart, StructField};
    match expr {
        Expr::Literal(_, _) => {}
        Expr::Ident(name, _) => {
            insert_ref_name(refs, name);
        }
        Expr::Call(c) => {
            collect_expr_refs(&c.callee, refs);
            for a in &c.args {
                collect_expr_refs(&a.value, refs);
            }
            if let Some(b) = &c.trailing_block {
                collect_block_refs(b, refs);
            }
        }
        Expr::Member(m) => {
            // Only the object is a reference; the field name is not.
            collect_expr_refs(&m.object, refs);
        }
        Expr::Index(i) => {
            collect_expr_refs(&i.object, refs);
            collect_expr_refs(&i.index, refs);
        }
        Expr::BinOp(b) => {
            collect_expr_refs(&b.left, refs);
            collect_expr_refs(&b.right, refs);
        }
        Expr::UnaryOp(u) => collect_expr_refs(&u.operand, refs),
        Expr::Cast(c) => collect_expr_refs(&c.expression, refs),
        Expr::Try(t) => collect_expr_refs(&t.expr, refs),
        Expr::Range(r) => {
            collect_expr_refs(&r.start, refs);
            collect_expr_refs(&r.end, refs);
        }
        Expr::StringInterp(s) => {
            for part in &s.parts {
                if let InterpPart::Expr(e) = part {
                    collect_expr_refs(e, refs);
                }
            }
        }
        Expr::StructLit(s) => {
            // The type name IS a reference (constructing needs it).
            insert_ref_name(refs, &s.name);
            for f in &s.fields {
                match f {
                    StructField::Named(_, v) => collect_expr_refs(v, refs),
                    StructField::Spread(e) => collect_expr_refs(e, refs),
                }
            }
        }
        Expr::ListLit(l) => {
            for e in &l.elements {
                collect_expr_refs(e, refs);
            }
        }
        Expr::Tuple(elements, _) => {
            for e in elements {
                collect_expr_refs(e, refs);
            }
        }
        Expr::Closure(c) => collect_expr_refs(&c.body, refs),
        Expr::If(if_expr) => {
            collect_expr_refs(&if_expr.condition, refs);
            collect_block_refs(&if_expr.then_block, refs);
            for (_, block) in &if_expr.else_if_clauses {
                collect_block_refs(block, refs);
            }
            if let Some(block) = &if_expr.else_block {
                collect_block_refs(block, refs);
            }
        }
        Expr::Route(route) => {
            collect_expr_refs(&route.scrutinee, refs);
            for arm in &route.arms {
                if let Some(guard) = &arm.guard {
                    collect_expr_refs(guard, refs);
                }
                match &arm.body {
                    compiler::ast::MatchBody::Block(block) => collect_block_refs(block, refs),
                    compiler::ast::MatchBody::Expr(expr) => collect_expr_refs(expr, refs),
                }
            }
        }
        Expr::Spread(s) => collect_expr_refs(&s.expr, refs),
    }
}

fn collect_type_refs(ty: &TypeExpr, refs: &mut HashSet<String>) {
    match ty {
        TypeExpr::Named(name, args, _) => {
            insert_ref_name(refs, name);
            for a in args {
                collect_type_refs(a, refs);
            }
        }
        TypeExpr::Tuple(elems, _) => {
            for e in elems {
                collect_type_refs(e, refs);
            }
        }
        TypeExpr::Collection(inner, _) => collect_type_refs(inner, refs),
        TypeExpr::FixedArray(inner, _, _) => collect_type_refs(inner, refs),
        TypeExpr::Pointer(inner, _, _) => collect_type_refs(inner, refs),
        TypeExpr::Reference(inner, _, _) => collect_type_refs(inner, refs),
        TypeExpr::Function(params, ret, _) => {
            for p in params {
                collect_type_refs(p, refs);
            }
            collect_type_refs(ret, refs);
        }
        TypeExpr::CFunction(params, ret, _) => {
            for param in params {
                collect_type_refs(param, refs);
            }
            collect_type_refs(ret, refs);
        }
    }
}

/// Import path → bound-name rendering for messages (alias wins).
#[allow(dead_code)]
fn import_display(path: &[String], alias: &Option<String>) -> String {
    match alias {
        Some(a) => format!("{} as {a}", path.join("::")),
        None => path.join("::"),
    }
}

// ── L-003: missing docs on public items (default-off style rule) ─────────────

/// Warn on `export`-wrapped functions, structs, enums, and traits
/// (plus their members) missing consecutive `///` doc comments.
/// Presence uses the shared `analysis::doc_comment_for` — the same
/// rule hover and `noct doc` render through — so lint never disagrees
/// with the docs. Non-exported items are private and never warn.
fn check_missing_docs(program: &Program, source: &str, out: &mut Vec<Warning>) {
    for item in &program.items {
        // Peel public wrappers. Explicit private items stay out of public API
        // documentation, as do legacy unexported declarations.
        let mut inner = item;
        let mut public = false;
        while let Item::Export(next) | Item::Public(next) = inner {
            public = true;
            inner = next;
        }
        if !public || matches!(inner, Item::Private(_)) {
            continue;
        }
        match inner {
            Item::Function(f) => {
                check_doc(source, out, "function", &f.name, f.span.start);
            }
            Item::Struct(s) => {
                check_doc(source, out, "struct", &s.name, s.span.start);
                for field in &s.fields {
                    check_doc(source, out, "struct field", &field.name, field.span.start);
                }
            }
            Item::Enum(e) => {
                check_doc(source, out, "enum", &e.name, e.span.start);
                for variant in &e.variants {
                    check_doc(
                        source,
                        out,
                        "enum variant",
                        &variant.name,
                        variant.span.start,
                    );
                }
            }
            Item::Trait(t) => {
                check_doc(source, out, "trait", &t.name, t.span.start);
                for member in &t.members {
                    check_doc(source, out, "trait method", &member.name, member.span.start);
                }
            }
            // Consts, tasks, mods, impls, derives, and bare decls are
            // out of scope for L-003 (functions/structs/enums/traits
            // plus members only).
            _ => {}
        }
    }
}

fn check_doc(source: &str, out: &mut Vec<Warning>, kind: &str, name: &str, span_start: usize) {
    if doc_comment_for(source, span_start).is_none() {
        out.push(warn_l003(kind, name, line_of(source, span_start)));
    }
}

/// L-004: Prefer whole-module import over 3+ per-item imports from one module.
/// For each module path that has 3+ item imports (e.g., `import m::A`, `import m::B`, `import m::C`),
/// suggest consolidating to a single `import m` (or `import m as alias`).
fn check_import_style(program: &Program, source: &str, out: &mut Vec<Warning>) {
    use std::collections::HashMap;
    // Count item imports per module path
    let mut module_imports: HashMap<Vec<String>, Vec<&ImportDecl>> = HashMap::new();
    for import in &program.imports {
        if import.path.len() >= 2 {
            // This is an item import (module::item), not a module import
            let module_path = import.path[..import.path.len() - 1].to_vec();
            module_imports.entry(module_path).or_default().push(import);
        }
    }
    for (module_path, imports) in module_imports {
        if imports.len() >= 3 {
            // Report on the first import of this group
            let first = imports[0];
            let module_str = module_path.join("::");
            out.push(warn_l004(
                &module_str,
                imports.len(),
                line_of(source, first.span.start),
            ));
        }
    }
}

fn warn_l004(module_path: &str, count: usize, line: usize) -> Warning {
    Warning {
        rule: "L-004",
        line,
        message: format!(
            "warning[L-004]: {count} item imports from `{module_path}` — consider `import {module_path}` instead"
        ),
        details: vec![
            "  = note: whole-module import reduces visual noise and enables re-exports".to_string(),
            format!("  = help: replace with `import {module_path}` and use `{module_path}::Item`"),
        ],
        fix: None,
    }
}

/// L-005: Fallible functions should return `Result<T, String>` or `Result<T, ErrorInfo>`.
/// Flags ad-hoc error types in function return types.
fn check_error_convention(program: &Program, source: &str, out: &mut Vec<Warning>) {
    for item in &program.items {
        check_item_error_convention(item, source, out);
    }
}

fn check_item_error_convention(item: &Item, source: &str, out: &mut Vec<Warning>) {
    match item {
        Item::Function(f) => {
            if let Some(ret) = &f.return_ty {
                check_type_for_adhoc_error(ret, source, out, f.span.start);
            }
        }
        Item::UiPulse(f) => {
            if let Some(ret) = &f.return_ty {
                check_type_for_adhoc_error(ret, source, out, f.span.start);
            }
        }
        Item::Task(t) => {
            // Tasks return Int handle, not Result
        }
        Item::BareDecl(b) => {
            if let Some(ret) = &b.return_ty {
                check_type_for_adhoc_error(ret, source, out, b.span.start);
            }
        }
        Item::Mod(m) => {
            for s in &m.items {
                check_stmt_error_convention(s, source, out);
            }
        }
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => {
            check_item_error_convention(inner, source, out)
        }
        _ => {}
    }
}

fn check_stmt_error_convention(stmt: &Stmt, source: &str, out: &mut Vec<Warning>) {
    match stmt {
        Stmt::Function(f) => {
            if let Some(ret) = &f.return_ty {
                check_type_for_adhoc_error(ret, source, out, f.span.start);
            }
        }
        Stmt::Task(t) => {
            // Tasks return Int handle, not Result
        }
        _ => {}
    }
}

fn check_type_for_adhoc_error(
    ty: &TypeExpr,
    source: &str,
    out: &mut Vec<Warning>,
    span_start: usize,
) {
    // Check for Result<T, E> where E is not String and not ErrorInfo
    if let TypeExpr::Named(name, args, _) = ty {
        if name == "Result" && args.len() == 2 {
            if let TypeExpr::Named(inner_name, _, _) = &args[1] {
                // Get the last segment (unqualified name) for comparison
                let simple_name = inner_name.split("::").last().unwrap_or(inner_name);
                if simple_name != "String" && simple_name != "ErrorInfo" {
                    out.push(warn_l005(inner_name, line_of(source, span_start)));
                }
            }
        }
    }
}

fn warn_l005(error_type: &str, line: usize) -> Warning {
    Warning {
        rule: "L-005",
        line,
        message: format!(
            "warning[L-005]: fallible function uses ad-hoc error type `{error_type}` — prefer `Result<T, String>` or `Result<T, ErrorInfo>`"
        ),
        details: vec![
            "  = note: stdlib convention is Result<T, String> for fallible functions".to_string(),
            format!("  = help: change `{error_type}` to `String` or use `ErrorInfo`"),
        ],
        fix: None,
    }
}
