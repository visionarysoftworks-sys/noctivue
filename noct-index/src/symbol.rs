//! Symbols extracted from one file's unresolved AST.
//!
//! Extraction is a pure, pre-link walk: it never renames or merges anything,
//! so a symbol's `path` always names the file that declares it. Nested items
//! (struct fields, enum variants, trait members, impl methods, module
//! contents) become separate symbols linked by `container`.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use compiler::analysis::doc_comment_for;
use compiler::ast::{
    self, BareDecl, ExportAll, ExportAllExcept, FunctionSig, ImplBlock, ImportDecl, Item, Param,
    Program, StaticDecl, Stmt, StructDecl, TaskDecl, TraitDecl, TypeExpr,
};
use compiler::diagnostics::Span;
use serde::{Deserialize, Serialize};

/// What a [`Symbol`] declares.
///
/// The serde representation uses the same kebab-case names as
/// [`SymbolKind::as_str`], so persisted snapshots stay readable and stable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SymbolKind {
    /// A function (`fn`, or an unclassified bare declaration that looks like one).
    Function,
    /// A typed component surface.
    Component,
    /// A concurrent task (`task`).
    Task,
    /// A struct type.
    Struct,
    /// A struct field.
    Field,
    /// An enum type.
    Enum,
    /// An enum variant.
    Variant,
    /// A trait.
    Trait,
    /// A method in an `impl` block or a trait member.
    Method,
    /// An `impl` block (named `impl Type` or `impl Trait for Type`).
    Impl,
    /// A constant.
    Const,
    /// A mutable top-level declaration.
    Static,
    /// A module declaration.
    Mod,
    /// An import binding.
    Import,
    /// A re-export (`export import`, `export *`).
    ReExport,
    /// Anything else, including unclassified bare declarations.
    Other,
}

impl SymbolKind {
    /// Stable lower-case name, useful for protocol or JSON adapters.
    pub fn as_str(&self) -> &'static str {
        match self {
            SymbolKind::Function => "function",
            SymbolKind::Component => "component",
            SymbolKind::Task => "task",
            SymbolKind::Struct => "struct",
            SymbolKind::Field => "field",
            SymbolKind::Enum => "enum",
            SymbolKind::Variant => "variant",
            SymbolKind::Trait => "trait",
            SymbolKind::Method => "method",
            SymbolKind::Impl => "impl",
            SymbolKind::Const => "const",
            SymbolKind::Static => "static",
            SymbolKind::Mod => "mod",
            SymbolKind::Import => "import",
            SymbolKind::ReExport => "re-export",
            SymbolKind::Other => "other",
        }
    }
}

/// One named declaration in one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    /// Declared name. Impl blocks use their rendered header instead
    /// (`impl Point`), because they have no identifier of their own.
    pub name: String,
    /// What kind of declaration this is.
    pub kind: SymbolKind,
    /// File that declares the symbol.
    pub path: PathBuf,
    /// Byte span of the whole declaration in that file.
    pub span: Span,
    /// Enclosing declaration name (struct for fields, enum for variants,
    /// type for impl methods, module for nested items).
    pub container: Option<String>,
    /// Compact one-line rendering, e.g. `fn area(side: Int) -> Int`.
    pub signature: String,
    /// True when the declaration is under an `export` wrapper (or is itself a
    /// re-export).
    pub exported: bool,
    /// Consecutive `///` doc comment immediately above the declaration.
    pub doc: Option<String>,
}

/// Deterministic symbol order: file path, then span, then name and kind.
pub(crate) fn symbol_order(a: &Symbol, b: &Symbol) -> Ordering {
    a.path
        .cmp(&b.path)
        .then(a.span.start.cmp(&b.span.start))
        .then(a.span.end.cmp(&b.span.end))
        .then(a.name.cmp(&b.name))
        .then(a.kind.cmp(&b.kind))
}

/// Extract every symbol declared in `program`, in deterministic order.
pub(crate) fn extract_symbols(path: &Path, source: &str, program: &Program) -> Vec<Symbol> {
    let mut out = Vec::new();
    for import in &program.imports {
        push_import(&mut out, path, source, import, SymbolKind::Import, false);
    }
    walk_items(&mut out, path, source, &program.items, None, false);
    out.sort_by(symbol_order);
    out
}

// ── Item walk ────────────────────────────────────────────────────────────────

fn walk_items(
    out: &mut Vec<Symbol>,
    path: &Path,
    source: &str,
    items: &[Item],
    container: Option<&str>,
    exported: bool,
) {
    for item in items {
        match item {
            Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => walk_items(
                out,
                path,
                source,
                std::slice::from_ref(inner.as_ref()),
                container,
                true,
            ),
            Item::BareDecl(decl) => push(
                out,
                path,
                &decl.name,
                SymbolKind::Other,
                decl.span.clone(),
                container,
                bare_signature(decl),
                exported,
                source,
            ),
            Item::Function(decl) => push(
                out,
                path,
                &decl.name,
                SymbolKind::Function,
                decl.span.clone(),
                container,
                function_signature("fn", &decl.name, &decl.params, decl.return_ty.as_ref()),
                exported,
                source,
            ),
            Item::Task(decl) => push(
                out,
                path,
                &decl.name,
                SymbolKind::Task,
                decl.span.clone(),
                container,
                task_signature(decl),
                exported,
                source,
            ),
            Item::UiModel(model) => push(
                out,
                path,
                &model.name,
                SymbolKind::Struct,
                model.span.clone(),
                container,
                format!("model {}", model.name),
                exported,
                source,
            ),
            Item::UiPulse(decl) => push(
                out,
                path,
                &decl.name,
                SymbolKind::Function,
                decl.span.clone(),
                container,
                function_signature("pulse", &decl.name, &decl.params, decl.return_ty.as_ref()),
                exported,
                source,
            ),
            Item::UiSurface(decl) => push(
                out,
                path,
                &decl.name,
                SymbolKind::Component,
                decl.span.clone(),
                container,
                function_signature("surface", &decl.name, &decl.params, None),
                exported,
                source,
            ),
            Item::UiBind(_) => {}
            Item::Struct(decl) => push_struct(out, path, source, decl, container, exported),
            Item::Enum(decl) => {
                push(
                    out,
                    path,
                    &decl.name,
                    SymbolKind::Enum,
                    decl.span.clone(),
                    container,
                    format!("enum {}", decl.name),
                    exported,
                    source,
                );
                for variant in &decl.variants {
                    let payload: Vec<String> = variant.fields.iter().map(type_string).collect();
                    push(
                        out,
                        path,
                        &variant.name,
                        SymbolKind::Variant,
                        variant.span.clone(),
                        Some(decl.name.as_str()),
                        format!("{}({})", variant.name, payload.join(", ")),
                        exported,
                        source,
                    );
                }
            }
            Item::Trait(decl) => push_trait(out, path, source, decl, container, exported),
            Item::Impl(block) => push_impl(out, path, source, block, container, exported),
            Item::Alias(alias) => push(
                out,
                path,
                &alias.name,
                SymbolKind::Other,
                alias.span.clone(),
                container,
                format!(
                    "alias {}: {}",
                    alias.name,
                    type_string(&alias.target)
                ),
                exported,
                source,
            ),
            Item::Derive(_) => {}
            Item::Const(decl) => push(
                out,
                path,
                &decl.name,
                SymbolKind::Const,
                decl.span.clone(),
                container,
                format!(
                    "const {}: {}",
                    decl.name,
                    decl.ty
                        .as_ref()
                        .map(type_string)
                        .unwrap_or_else(|| "inferred".to_string())
                ),
                exported,
                source,
            ),
            Item::Static(decl) => push_static(out, path, source, decl, container, exported),
            Item::Mod(decl) => {
                push(
                    out,
                    path,
                    &decl.name,
                    SymbolKind::Mod,
                    decl.span.clone(),
                    container,
                    format!("mod {}", decl.name),
                    exported,
                    source,
                );
                walk_mod_stmts(out, path, source, &decl.items, &decl.name, exported);
            }
            Item::ReExport(import) => {
                push_import(out, path, source, import, SymbolKind::ReExport, true)
            }
            Item::ExportAll(export) => push_export_all(out, path, source, export),
            Item::ExportAllExcept(export) => push_export_all_except(out, path, source, export),
        }
    }
}

fn push_struct(
    out: &mut Vec<Symbol>,
    path: &Path,
    source: &str,
    decl: &StructDecl,
    container: Option<&str>,
    exported: bool,
) {
    push(
        out,
        path,
        &decl.name,
        SymbolKind::Struct,
        decl.span.clone(),
        container,
        format!("struct {}", decl.name),
        exported,
        source,
    );
    for field in &decl.fields {
        push(
            out,
            path,
            &field.name,
            SymbolKind::Field,
            field.span.clone(),
            Some(decl.name.as_str()),
            type_string(&field.ty),
            exported,
            source,
        );
    }
}

fn push_trait(
    out: &mut Vec<Symbol>,
    path: &Path,
    source: &str,
    decl: &TraitDecl,
    container: Option<&str>,
    exported: bool,
) {
    push(
        out,
        path,
        &decl.name,
        SymbolKind::Trait,
        decl.span.clone(),
        container,
        format!("trait {}", decl.name),
        exported,
        source,
    );
    for member in &decl.members {
        push(
            out,
            path,
            &member.name,
            SymbolKind::Method,
            member.span.clone(),
            Some(decl.name.as_str()),
            trait_member_signature(member),
            exported,
            source,
        );
    }
}

fn push_impl(
    out: &mut Vec<Symbol>,
    path: &Path,
    source: &str,
    block: &ImplBlock,
    container: Option<&str>,
    exported: bool,
) {
    let type_name = type_string(&block.ty);
    let header = match &block.for_trait {
        Some(trait_ty) => format!("impl {} for {}", type_string(trait_ty), type_name),
        None => format!("impl {}", type_name),
    };
    push(
        out,
        path,
        &header,
        SymbolKind::Impl,
        block.span.clone(),
        container,
        header.clone(),
        exported,
        source,
    );
    for method in &block.methods {
        push(
            out,
            path,
            &method.name,
            SymbolKind::Method,
            method.span.clone(),
            Some(type_name.as_str()),
            function_signature(
                "fn",
                &method.name,
                &method.params,
                method.return_ty.as_ref(),
            ),
            exported,
            source,
        );
    }
}

fn push_static(
    out: &mut Vec<Symbol>,
    path: &Path,
    source: &str,
    decl: &StaticDecl,
    container: Option<&str>,
    exported: bool,
) {
    let header = format!(
        "static {}{}: {}",
        if decl.mutable { "mut " } else { "" },
        decl.name,
        type_string(&decl.ty)
    );
    push(
        out,
        path,
        &decl.name,
        SymbolKind::Static,
        decl.span.clone(),
        container,
        header,
        exported,
        source,
    );
}

fn push_import(
    out: &mut Vec<Symbol>,
    path: &Path,
    source: &str,
    import: &ImportDecl,
    kind: SymbolKind,
    exported: bool,
) {
    let mut signature = String::from(match kind {
        SymbolKind::ReExport => "export import ",
        _ => "import ",
    });
    signature.push_str(&import.path.join("::"));
    if let Some(alias) = &import.alias {
        signature.push_str(" as ");
        signature.push_str(alias);
    }
    push(
        out,
        path,
        &import_name(import),
        kind,
        import.span.clone(),
        None,
        signature,
        exported,
        source,
    );
}

fn push_export_all(out: &mut Vec<Symbol>, path: &Path, source: &str, export: &ExportAll) {
    push(
        out,
        path,
        "*",
        SymbolKind::ReExport,
        export.span.clone(),
        None,
        String::from("export *"),
        true,
        source,
    );
}

fn push_export_all_except(
    out: &mut Vec<Symbol>,
    path: &Path,
    source: &str,
    export: &ExportAllExcept,
) {
    push(
        out,
        path,
        "*",
        SymbolKind::ReExport,
        export.span.clone(),
        None,
        format!("export * except {}", export.excluded.join(", ")),
        true,
        source,
    );
}

// ── Module contents ─────────────────────────────────────────────────────────

/// Walk the statements of a `mod` body. Only declarations are indexed; code
/// inside function bodies is deliberately not descended into.
fn walk_mod_stmts(
    out: &mut Vec<Symbol>,
    path: &Path,
    source: &str,
    stmts: &[Stmt],
    container: &str,
    exported: bool,
) {
    for stmt in stmts {
        match stmt {
            Stmt::Function(decl) => push(
                out,
                path,
                &decl.name,
                SymbolKind::Function,
                decl.span.clone(),
                Some(container),
                function_signature("fn", &decl.name, &decl.params, decl.return_ty.as_ref()),
                exported,
                source,
            ),
            Stmt::Task(decl) => push(
                out,
                path,
                &decl.name,
                SymbolKind::Task,
                decl.span.clone(),
                Some(container),
                task_signature(decl),
                exported,
                source,
            ),
            Stmt::Struct(decl) => push_struct(out, path, source, decl, Some(container), exported),
            Stmt::BareField(field) => push(
                out,
                path,
                &field.name,
                SymbolKind::Field,
                field.span.clone(),
                Some(container),
                type_string(&field.ty),
                exported,
                source,
            ),
            Stmt::Decl(decl) => push(
                out,
                path,
                &decl.name,
                SymbolKind::Other,
                decl.span.clone(),
                Some(container),
                decl.name.clone(),
                exported,
                source,
            ),
            _ => {}
        }
    }
}

// ── Rendering helpers ───────────────────────────────────────────────────────

fn import_name(import: &ImportDecl) -> String {
    match (&import.alias, import.path.last()) {
        (Some(alias), _) => alias.clone(),
        (None, Some(last)) => last.clone(),
        (None, None) => String::from("<import>"),
    }
}

fn function_signature(
    keyword: &str,
    name: &str,
    params: &[Param],
    return_ty: Option<&TypeExpr>,
) -> String {
    let mut signature = format!("{keyword} {name}({})", params_string(params));
    if let Some(ty) = return_ty {
        signature.push_str(" -> ");
        signature.push_str(&type_string(ty));
    }
    signature
}

fn task_signature(decl: &TaskDecl) -> String {
    format!("task {}({})", decl.name, params_string(&decl.params))
}

fn trait_member_signature(member: &FunctionSig) -> String {
    let mut signature = format!("fn {}({})", member.name, params_string(&member.params));
    if let Some(ty) = &member.return_ty {
        signature.push_str(" -> ");
        signature.push_str(&type_string(ty));
    }
    signature
}

fn params_string(params: &[Param]) -> String {
    params
        .iter()
        .map(|param| format!("{}: {}", param.name, type_string(&param.ty)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn bare_signature(decl: &BareDecl) -> String {
    let mut signature = format!("{}(", decl.name);
    if let Some(params) = &decl.params {
        signature.push_str(&params_string(params));
    }
    signature.push(')');
    if let Some(ty) = &decl.return_ty {
        signature.push_str(" -> ");
        signature.push_str(&type_string(ty));
    }
    signature
}

fn type_string(ty: &TypeExpr) -> String {
    ast::type_expr_to_string(ty)
}

#[allow(clippy::too_many_arguments)]
fn push(
    out: &mut Vec<Symbol>,
    path: &Path,
    name: &str,
    kind: SymbolKind,
    span: Span,
    container: Option<&str>,
    signature: String,
    exported: bool,
    source: &str,
) {
    let doc = doc_comment_for(source, span.start);
    out.push(Symbol {
        name: name.to_string(),
        kind,
        path: path.to_path_buf(),
        span,
        container: container.map(str::to_string),
        signature,
        exported,
        doc,
    });
}
