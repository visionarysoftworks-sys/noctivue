//! Completion requests (`textDocument/completion`).
//!
//! Boundary: adapts completion candidates into LSP items; nestpkg manifests
//! get their own completion table.
//!
//! # Contexts
//!
//! The text before the cursor decides the context; each context has a
//! documented heuristic and falls through to the next one when it cannot be
//! answered:
//!
//! - **Member access** (`base.` / `base.partial`, also `base::`): the base
//!   type is resolved from the typed HIR when possible, else from source
//!   annotations (`let`/`var` type, parameter type, struct-literal name),
//!   else from the workspace index (the base is itself a type, or a function
//!   whose recorded return type names one). Members come from the current
//!   file's AST (struct fields, enum variants, trait members, impl methods)
//!   plus `index.members(type)`. The HIR lookup unwraps wrappers
//!   (`Option<User>` completes `User`'s members) - a heuristic, not
//!   monomorphisation.
//!   `@ui` token families use the compiler's registered member table.
//! - **Import paths** (`import ` / `import @` / `import a::`): module
//!   segments derived from the index's known files (package directory name
//!   plus the path under `<package>/lib`), and stdlib package/module names
//!   from [`compiler::modules::stdlib_root`] when it is discoverable. Bounded
//!   by what the index holds; no index means fall back.
//! - **Match arms**: on a new arm line of `match scrutinee:`, the scrutinee's
//!   enum variants (when the type is inferable from the HIR or a source
//!   annotation) plus `_`.
//!
//! Anything else - and any failure of the above - keeps the general
//! resolved-program completion list (items + keywords).

use compiler::analysis::{find_type_at, get_completions, nominal_name_of, AnalysisResult};
use compiler::ast::{
    self, Block, Expr, FunctionBody, Item, MatchBody, Param, Program, Stmt, TypeExpr,
};
use compiler::hir::types::Ty;
use lsp_server::Request;
use lsp_types::*;

use crate::convert::{completion_to_lsp, line_position, uri_to_fs_path};
use crate::handlers::ast_util::{self, split_top_level, AstVisitor};
use crate::nestpkg;
use crate::text::LineIndex;
use crate::worker::RequestContext;

impl RequestContext {
    pub(crate) fn handle_completion(&mut self, req: Request) {
        let params: CompletionParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid completion params: {error}"));
                return;
            }
        };
        let uri = params.text_document_position.text_document.uri;
        let position = params.text_document_position.position;

        if nestpkg::is_nestpkg_uri(&uri) {
            let result = self
                .text_at(&uri)
                .map(|text| nestpkg::get_completions(&uri, &text, position))
                .unwrap_or_default();
            self.send_value(req.id, result);
            return;
        }
        let result: Vec<CompletionItem> = match self.cached_analysis(&uri) {
            Some(analysis) => complete(self, &uri, &analysis, position),
            None => Vec::new(),
        };
        self.send_value(req.id, result);
    }
}

/// Context-sensitive completion with the general list as the fallback.
fn complete(
    context: &RequestContext,
    uri: &Uri,
    analysis: &AnalysisResult,
    position: Position,
) -> Vec<CompletionItem> {
    let text = &analysis.source;
    let Some(offset) = LineIndex::new(text).position_to_byte(text, position) else {
        return general_completions(analysis);
    };
    if let Some(items) = ui_token_completions(analysis, offset) {
        return items;
    }
    if let Some(items) = ui_provider_completions(analysis, offset) {
        return items;
    }
    if let Some(items) = member_completions(context, uri, analysis, offset) {
        return items;
    }
    if let Some(items) = import_completions(context, text, offset) {
        return items;
    }
    if let Some(items) = route_arm_completions(context, analysis, offset) {
        return items;
    }
    if let Some(items) = match_arm_completions(context, analysis, offset) {
        return items;
    }
    general_completions(analysis)
}

fn general_completions(analysis: &AnalysisResult) -> Vec<CompletionItem> {
    get_completions(&analysis.resolved)
        .into_iter()
        .map(completion_to_lsp)
        .collect()
}

fn ui_token_completions(analysis: &AnalysisResult, offset: usize) -> Option<Vec<CompletionItem>> {
    let member = member_context(&analysis.source, offset)?;
    let has_ui_import = analysis.resolved.imports.iter().any(|import| {
        import.path.len() == 1 && import.path.first().is_some_and(|part| part == "@ui")
    });
    if !has_ui_import {
        return None;
    }
    let members = compiler::typeck::ui_token_members(&member.base);
    if members.is_empty() {
        return None;
    }
    let prefix = member.partial.to_lowercase();
    Some(
        members
            .iter()
            .filter(|name| name.to_lowercase().starts_with(&prefix))
            .map(|name| CompletionItem {
                label: (*name).to_string(),
                kind: Some(CompletionItemKind::ENUM_MEMBER),
                detail: Some(format!("built-in {} token", member.base)),
                ..Default::default()
            })
            .collect(),
    )
}

fn ui_provider_completions(
    analysis: &AnalysisResult,
    offset: usize,
) -> Option<Vec<CompletionItem>> {
    let has_ui_import = analysis.resolved.imports.iter().any(|import| {
        import.path.len() == 1 && import.path.first().is_some_and(|part| part == "@ui")
    });
    if !has_ui_import || !inside_ui_surface(&analysis.resolved.items, offset) {
        return None;
    }

    let source = &analysis.source;
    if let Some((component, prefix)) = ui_event_context(analysis, offset) {
        let prefix = prefix.to_lowercase();
        return Some(
            compiler::typeck::ui_component_events(&component)
                .into_iter()
                .filter(|event| event.to_lowercase().starts_with(&prefix))
                .map(|event| CompletionItem {
                    label: event.to_string(),
                    kind: Some(CompletionItemKind::EVENT),
                    detail: Some(format!("`{component}` event")),
                    ..Default::default()
                })
                .collect(),
        );
    }

    if let Some((component, prefix)) = ui_property_context(source, offset) {
        let prefix = prefix.to_lowercase();
        return Some(
            compiler::typeck::ui_component_properties(&component)
                .into_iter()
                .filter(|property| property.to_lowercase().starts_with(&prefix))
                .map(|property| CompletionItem {
                    label: property.to_string(),
                    kind: Some(CompletionItemKind::PROPERTY),
                    detail: Some(format!("`{component}` property")),
                    ..Default::default()
                })
                .collect(),
        );
    }

    let line_start = source[..offset].rfind('\n').map_or(0, |index| index + 1);
    let line_prefix = &source[line_start..offset];
    let prefix = line_prefix.trim();
    if !line_prefix.chars().all(char::is_whitespace) && !prefix.chars().all(is_identifier_char) {
        return None;
    }

    let prefix = prefix.to_lowercase();
    Some(
        compiler::typeck::ui_component_names()
            .iter()
            .filter(|name| name.starts_with(&prefix))
            .map(|name| CompletionItem {
                label: (*name).to_string(),
                kind: Some(CompletionItemKind::FUNCTION),
                detail: Some("built-in UI component".to_string()),
                ..Default::default()
            })
            .collect(),
    )
}

fn ui_event_context(analysis: &AnalysisResult, offset: usize) -> Option<(String, String)> {
    let line_start = analysis.source[..offset]
        .rfind('\n')
        .map_or(0, |index| index + 1);
    let line_prefix = &analysis.source[line_start..offset];
    let event_prefix = line_prefix.trim_start().strip_prefix("on ")?;
    if !event_prefix.chars().all(is_identifier_char) {
        return None;
    }

    struct EventOwner {
        offset: usize,
        found: Option<(usize, String)>,
    }

    impl AstVisitor for EventOwner {
        fn expr(&mut self, expression: &Expr) {
            let Expr::Call(call) = expression else {
                return;
            };
            let Expr::Ident(name, _) = call.callee.as_ref() else {
                return;
            };
            let Some(block) = &call.trailing_block else {
                return;
            };
            if block.span.start <= self.offset
                && self.offset <= block.span.end
                && !compiler::typeck::ui_component_events(name).is_empty()
            {
                let width = block.span.end - block.span.start;
                if self
                    .found
                    .as_ref()
                    .is_none_or(|(current_width, _)| width < *current_width)
                {
                    self.found = Some((width, name.clone()));
                }
            }
        }
    }

    let mut owner = EventOwner {
        offset,
        found: None,
    };
    ast_util::visit_program(&analysis.resolved, &mut owner);
    owner
        .found
        .map(|(_, component)| (component, event_prefix.trim().to_string()))
}

fn inside_ui_surface(items: &[Item], offset: usize) -> bool {
    items.iter().any(|item| match item {
        Item::UiSurface(surface) => surface.span.start <= offset && offset <= surface.span.end,
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => {
            inside_ui_surface(std::slice::from_ref(inner.as_ref()), offset)
        }
        _ => false,
    })
}

fn ui_property_context(source: &str, offset: usize) -> Option<(String, String)> {
    let before = source.get(..offset)?;
    let mut open_parens = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    for (index, ch) in before.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' => open_parens.push(index),
            ')' => {
                open_parens.pop();
            }
            _ => {}
        }
    }
    let open = *open_parens.last()?;
    let head = before[..open].trim_end();
    let component_start = head
        .rfind(|ch: char| !is_identifier_char(ch))
        .map_or(0, |index| index + 1);
    let component = &head[component_start..];
    if !compiler::typeck::ui_component_names().contains(&component) {
        return None;
    }

    let arguments = &before[open + 1..];
    let mut depth = 0usize;
    let mut last_separator = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    for (index, ch) in arguments.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => last_separator = index + ch.len_utf8(),
            _ => {}
        }
    }
    let current = arguments[last_separator..].trim();
    if current.contains(':') || !current.chars().all(is_identifier_char) {
        return None;
    }
    Some((component.to_string(), current.to_string()))
}

fn is_identifier_char(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphanumeric()
}

// ── Member access ──────────────────────────────────────────────────────────

/// The base expression name and partial member after a `.`/`::` separator.
struct MemberContext {
    /// Identifier immediately before the separator (the last segment of a
    /// chained base).
    base: String,
    /// Byte offset just past `base` (used to query the HIR).
    base_end: usize,
    /// Already-typed member prefix after the separator (may be empty).
    partial: String,
}

/// `Some(context)` when the text before `offset` ends with
/// `<base>.` / `<base>::` / `<base>.<partial>` / `<base>::<partial>`.
fn member_context(text: &str, offset: usize) -> Option<MemberContext> {
    let before = &text[..offset];
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line = &before[line_start..];
    let partial_start = line
        .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
        .map(|i| i + 1)
        .unwrap_or(0);
    let partial = &line[partial_start..];
    let head = line[..partial_start].trim_end();
    let separator = if head.ends_with("::") {
        2
    } else if head.ends_with('.') {
        1
    } else {
        return None;
    };
    let base_end = head.len() - separator;
    let base_part = &head[..base_end];
    let base_start = base_part
        .rfind(|c: char| !(c.is_alphanumeric() || c == '_'))
        .map(|i| i + 1)
        .unwrap_or(0);
    let base = &base_part[base_start..];
    if base.is_empty() {
        return None;
    }
    Some(MemberContext {
        base: base.to_string(),
        base_end: line_start + base_end,
        partial: partial.to_string(),
    })
}

fn member_completions(
    context: &RequestContext,
    uri: &Uri,
    analysis: &AnalysisResult,
    offset: usize,
) -> Option<Vec<CompletionItem>> {
    let member = member_context(&analysis.source, offset)?;
    let type_name = resolve_base_type(context, uri, analysis, &member)?;
    let mut items = ast_member_items(&analysis.resolved, &type_name);
    if let Some(symbols) = context.index_members_for_type(&type_name) {
        items.extend(symbols.iter().map(index_member_item));
    }
    if !member.partial.is_empty() {
        let prefix = member.partial.to_lowercase();
        items.retain(|item| item.label.to_lowercase().starts_with(&prefix));
    }
    dedup_items(&mut items);
    Some(items)
}

/// The type name of the member base, cheapest source first.
fn resolve_base_type(
    context: &RequestContext,
    uri: &Uri,
    analysis: &AnalysisResult,
    member: &MemberContext,
) -> Option<String> {
    let text = &analysis.source;
    // 1. The typed HIR knows the base expression's type whatever its shape
    //    (`user.`, `user.address.`, `make_user().`).
    if member.base_end > 0 {
        let probe = member.base_end - 1;
        let position = LineIndex::new(text).byte_to_position(text, probe);
        if let Some(ty) = find_type_at(&analysis.typed, text, line_position(position)) {
            if let Some(name) = nominal_name_of(&ty) {
                return Some(name);
            }
        }
    }
    // 2. Source annotations: let/var, parameters, struct literals.
    if let Some(name) = annotation_type(&analysis.resolved, &member.base, member.base_end) {
        return Some(name);
    }
    // 3. The workspace index: the base may be a type itself (`Color.`) or a
    //    function whose recorded signature carries the return type.
    let from = uri_to_fs_path(uri.as_str())?;
    for symbol in context.index_definitions(&member.base, &from)? {
        match symbol.kind {
            noct_index::SymbolKind::Struct
            | noct_index::SymbolKind::Enum
            | noct_index::SymbolKind::Trait => return Some(symbol.name.clone()),
            noct_index::SymbolKind::Function
            | noct_index::SymbolKind::Method
            | noct_index::SymbolKind::Task => {
                if let Some(returned) = return_type_from_signature(&symbol.signature) {
                    return Some(returned);
                }
            }
            _ => {}
        }
    }
    None
}

/// `fn f(a: Int) -> User` → `User` (the type name after the last `->`).
fn return_type_from_signature(signature: &str) -> Option<String> {
    let (_, tail) = signature.rsplit_once("->")?;
    nominal_type_name(tail.trim())
}

/// Leading identifier of a type rendering (`Option<Int>` → `Option`).
fn nominal_type_name(text: &str) -> Option<String> {
    let name: String = text
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect();
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

// ── Member items ───────────────────────────────────────────────────────────

/// Members declared in `type_name` by the current file's AST.
fn ast_member_items(program: &Program, type_name: &str) -> Vec<CompletionItem> {
    let mut items = Vec::new();
    for item in &program.items {
        match unexport(item) {
            Item::Struct(decl) if decl.name == type_name => {
                for field in &decl.fields {
                    items.push(CompletionItem {
                        label: field.name.clone(),
                        kind: Some(CompletionItemKind::FIELD),
                        detail: Some(ast::type_expr_to_string(&field.ty)),
                        ..Default::default()
                    });
                }
            }
            Item::Enum(decl) if decl.name == type_name => {
                for variant in &decl.variants {
                    let payload: Vec<String> = variant
                        .fields
                        .iter()
                        .enumerate()
                        .map(|(index, field)| {
                            let ty = ast::type_expr_to_string(field);
                            match variant.field_names.get(index).and_then(Option::as_deref) {
                                Some(name) => format!("{name}: {ty}"),
                                None => ty,
                            }
                        })
                        .collect();
                    items.push(variant_item(&variant.name, &payload, VariantStyle::Member));
                }
            }
            Item::Trait(decl) if decl.name == type_name => {
                for member in &decl.members {
                    items.push(method_item(
                        &member.name,
                        &function_label(&member.name, &member.params, member.return_ty.as_ref()),
                    ));
                }
            }
            Item::Impl(block) if nominal_type(&block.ty).as_deref() == Some(type_name) => {
                for method in &block.methods {
                    items.push(method_item(
                        &method.name,
                        &function_label(&method.name, &method.params, method.return_ty.as_ref()),
                    ));
                }
                // `impl Trait for Type` with the trait declared in this file.
                if let Some(trait_name) = block.for_trait.as_ref().and_then(nominal_type) {
                    for item in &program.items {
                        if let Item::Trait(trait_decl) = unexport(item) {
                            if trait_decl.name == trait_name {
                                for member in &trait_decl.members {
                                    items.push(method_item(
                                        &member.name,
                                        &function_label(
                                            &member.name,
                                            &member.params,
                                            member.return_ty.as_ref(),
                                        ),
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    items
}

fn unexport(item: &Item) -> &Item {
    match item {
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => unexport(inner),
        other => other,
    }
}

/// `Some(name)` for a simple named type, `None` for tuples/collections/…
fn nominal_type(ty: &TypeExpr) -> Option<String> {
    match ty {
        TypeExpr::Named(name, _, _) => Some(name.clone()),
        _ => None,
    }
}

enum VariantStyle {
    /// `Variant()` / `Variant(Int)` - expression position.
    Member,
    /// `Variant` / `Variant()` - match pattern position.
    Pattern,
}

fn variant_item(name: &str, payload: &[String], style: VariantStyle) -> CompletionItem {
    let label = match (&style, payload.is_empty()) {
        (VariantStyle::Member, true) => format!("{name}()"),
        (VariantStyle::Member, false) => format!("{name}({})", payload.join(", ")),
        (VariantStyle::Pattern, true) => name.to_string(),
        (VariantStyle::Pattern, false) => {
            let fields = payload
                .iter()
                .map(|field| match field.split_once(':') {
                    Some((field_name, _)) => format!("{}: _", field_name.trim()),
                    None => "_".to_string(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("{name}({fields})")
        }
    };
    CompletionItem {
        label,
        kind: Some(CompletionItemKind::ENUM_MEMBER),
        detail: Some(if payload.is_empty() {
            "enum variant".to_string()
        } else {
            format!("enum variant ({})", payload.join(", "))
        }),
        ..Default::default()
    }
}

fn method_item(name: &str, label: &str) -> CompletionItem {
    CompletionItem {
        label: name.to_string(),
        kind: Some(CompletionItemKind::METHOD),
        detail: Some(label.to_string()),
        ..Default::default()
    }
}

fn function_label(name: &str, params: &[Param], return_ty: Option<&TypeExpr>) -> String {
    let rendered = params
        .iter()
        .map(|param| format!("{}: {}", param.name, ast::type_expr_to_string(&param.ty)))
        .collect::<Vec<_>>()
        .join(", ");
    match return_ty {
        Some(ty) => format!("{name}({rendered}) -> {}", ast::type_expr_to_string(ty)),
        None => format!("{name}({rendered})"),
    }
}

/// One `index.members` symbol → a completion item.
fn index_member_item(symbol: &noct_index::Symbol) -> CompletionItem {
    match symbol.kind {
        noct_index::SymbolKind::Variant => {
            let payload = variant_payload(&symbol.name, &symbol.signature);
            variant_item(&symbol.name, &payload, VariantStyle::Member)
        }
        noct_index::SymbolKind::Method => CompletionItem {
            label: symbol.name.clone(),
            kind: Some(CompletionItemKind::METHOD),
            detail: Some(symbol.signature.clone()),
            ..Default::default()
        },
        _ => CompletionItem {
            label: symbol.name.clone(),
            kind: Some(CompletionItemKind::FIELD),
            detail: Some(match &symbol.container {
                Some(container) => format!("{container}.{}: {}", symbol.name, symbol.signature),
                None => symbol.signature.clone(),
            }),
            ..Default::default()
        },
    }
}

/// `Circle(radius: Int, label: String)` → `["radius: Int", "label: String"]`.
fn variant_payload(name: &str, signature: &str) -> Vec<String> {
    let Some(rest) = signature.strip_prefix(name) else {
        return Vec::new();
    };
    let Some(inner) = rest
        .trim()
        .strip_prefix('(')
        .and_then(|r| r.strip_suffix(')'))
    else {
        return Vec::new();
    };
    split_top_level(inner, ',')
        .into_iter()
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}

/// Stable dedup by (label, kind), keeping the first (AST) occurrence.
fn dedup_items(items: &mut Vec<CompletionItem>) {
    let mut seen: Vec<(String, Option<CompletionItemKind>)> = Vec::new();
    items.retain(|item| {
        let key = (item.label.clone(), item.kind);
        if seen.contains(&key) {
            false
        } else {
            seen.push(key);
            true
        }
    });
}

// ── Import paths ───────────────────────────────────────────────────────────

fn import_completions(
    context: &RequestContext,
    text: &str,
    offset: usize,
) -> Option<Vec<CompletionItem>> {
    let before = &text[..offset];
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let line = &before[line_start..];
    let trimmed = line.trim_start();
    let path_text = trimmed
        .strip_prefix("export import ")
        .or_else(|| trimmed.strip_prefix("import "))?;
    // Only a path being typed: identifiers, `::`, `@`, `-` (no alias,
    // string, comment or other trailing syntax).
    if !path_text
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '@' | ':'))
    {
        return None;
    }
    let segments: Vec<&str> = path_text.split("::").collect();
    let (partial, complete) = match segments.split_last() {
        Some((partial, complete)) => (*partial, complete),
        None => ("", &[][..]),
    };

    // Stdlib: `import @` / `import @io::`.
    let first = complete.first().copied().or(if partial.starts_with('@') {
        Some(partial)
    } else {
        None
    });
    if let Some(first) = first.filter(|segment| segment.starts_with('@')) {
        return stdlib_import_items(first, complete, partial);
    }

    // Workspace packages/modules from the index's known files.
    let files = context.index_file_paths()?;
    let mut module_paths: Vec<Vec<String>> = Vec::new();
    for (path, package_root) in &files {
        module_paths.push(module_path(path, package_root.as_deref()));
    }
    Some(suggest_segments(&module_paths, complete, partial))
}

/// Module path of one indexed file: package directory name, then the path
/// under `<package>/lib` (dirs + file stem).
fn module_path(path: &std::path::Path, package_root: Option<&std::path::Path>) -> Vec<String> {
    let mut segments = Vec::new();
    if let Some(root) = package_root {
        if let Some(name) = root.file_name() {
            segments.push(name.to_string_lossy().into_owned());
        }
        let lib = root.join("lib");
        if let Ok(relative) = path.strip_prefix(&lib) {
            push_relative_segments(relative, &mut segments);
            return segments;
        }
    }
    if let Some(stem) = path.file_stem() {
        segments.push(stem.to_string_lossy().into_owned());
    }
    segments
}

fn push_relative_segments(relative: &std::path::Path, segments: &mut Vec<String>) {
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        let mut name = component.as_os_str().to_string_lossy().into_owned();
        if components.peek().is_none() {
            // The file itself: drop the `.nv` extension.
            if let Some(stem) = name.strip_suffix(".nv") {
                name = stem.to_string();
            }
        }
        segments.push(name);
    }
}

fn stdlib_import_items(
    first: &str,
    complete: &[&str],
    partial: &str,
) -> Option<Vec<CompletionItem>> {
    let root = compiler::modules::stdlib_root()?;
    let package = first.trim_start_matches('@');
    if complete.is_empty() {
        // Package names directly under the stdlib root.
        let mut items = Vec::new();
        for entry in std::fs::read_dir(&root).ok()? {
            let entry = entry.ok()?;
            if !entry.path().is_dir() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with(partial.trim_start_matches('@')) {
                items.push(CompletionItem {
                    label: name.clone(),
                    kind: Some(CompletionItemKind::MODULE),
                    detail: Some(format!("@{name} (stdlib)")),
                    ..Default::default()
                });
            }
        }
        items.sort_by(|a, b| a.label.cmp(&b.label));
        return Some(items);
    }
    let package_dir = root.join(package);
    let mut module_paths = Vec::new();
    collect_file_modules(&package_dir, &mut Vec::new(), &mut module_paths);
    let typed: Vec<&str> = complete.iter().skip(1).copied().collect();
    Some(suggest_segments(&module_paths, &typed, partial))
}

/// Every `.nv` file under `dir` as a relative module path (dirs + stem).
fn collect_file_modules(
    dir: &std::path::Path,
    prefix: &mut Vec<String>,
    out: &mut Vec<Vec<String>>,
) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<std::path::PathBuf> = entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            if let Some(name) = path.file_name() {
                prefix.push(name.to_string_lossy().into_owned());
                collect_file_modules(&path, prefix, out);
                prefix.pop();
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("nv") {
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                let mut module = prefix.clone();
                module.push(stem.to_string());
                out.push(module);
            }
        }
    }
}

/// Next-segment suggestions for the typed `complete` prefix.
fn suggest_segments(
    module_paths: &[Vec<String>],
    complete: &[&str],
    partial: &str,
) -> Vec<CompletionItem> {
    let mut seen = std::collections::BTreeSet::new();
    let mut items = Vec::new();
    for path in module_paths {
        if path.len() <= complete.len() {
            continue;
        }
        if !complete
            .iter()
            .enumerate()
            .all(|(i, segment)| path.get(i).map(String::as_str) == Some(*segment))
        {
            continue;
        }
        let candidate = &path[complete.len()];
        if !candidate.starts_with(partial) || !seen.insert(candidate.clone()) {
            continue;
        }
        items.push(CompletionItem {
            label: candidate.clone(),
            kind: Some(CompletionItemKind::MODULE),
            detail: Some(path.join("::")),
            ..Default::default()
        });
    }
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items
}

// ── Match arms ─────────────────────────────────────────────────────────────

struct MatchFinder {
    offset: usize,
    best: Option<compiler::ast::MatchStmt>,
}

struct RouteFinder {
    offset: usize,
    best: Option<ast::RouteExpr>,
}

impl AstVisitor for MatchFinder {
    fn stmt(&mut self, stmt: &Stmt) {
        if let Stmt::Match(decl) = stmt {
            if decl.span.start <= self.offset
                && self.offset <= decl.span.end
                && self
                    .best
                    .as_ref()
                    .is_none_or(|best| decl.span.start >= best.span.start)
            {
                self.best = Some(decl.clone());
            }
        }
    }
}

impl AstVisitor for RouteFinder {
    fn expr(&mut self, expr: &Expr) {
        if let Expr::Route(route) = expr {
            if route.span.start <= self.offset
                && self.offset <= route.span.end
                && self
                    .best
                    .as_ref()
                    .is_none_or(|best| route.span.start >= best.span.start)
            {
                self.best = Some((**route).clone());
            }
        }
    }
}

fn route_arm_completions(
    context: &RequestContext,
    analysis: &AnalysisResult,
    offset: usize,
) -> Option<Vec<CompletionItem>> {
    let mut finder = RouteFinder { offset, best: None };
    ast_util::visit_program(&analysis.resolved, &mut finder);
    let route = finder.best?;
    arm_completions(
        context,
        analysis,
        offset,
        &route.scrutinee,
        route.span.start,
        true,
    )
}

fn match_arm_completions(
    context: &RequestContext,
    analysis: &AnalysisResult,
    offset: usize,
) -> Option<Vec<CompletionItem>> {
    let text = &analysis.source;
    // Pattern position only: the line so far is blank or a partial name
    // (a body line carries `:` or other syntax and is left alone).
    let before = &text[..offset];
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let prefix = before[line_start..].trim_start();
    if !prefix.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    let mut finder = MatchFinder { offset, best: None };
    ast_util::visit_program(&analysis.resolved, &mut finder);
    let match_stmt = finder.best?;
    arm_completions(
        context,
        analysis,
        offset,
        &match_stmt.scrutinee,
        match_stmt.span.start,
        false,
    )
}

fn arm_completions(
    context: &RequestContext,
    analysis: &AnalysisResult,
    offset: usize,
    scrutinee: &Expr,
    arm_span_start: usize,
    qualified_variants: bool,
) -> Option<Vec<CompletionItem>> {
    let text = &analysis.source;
    // Pattern position only: the line so far is blank or a partial name
    // (a body line carries `:` or other syntax and is left alone).
    let before = &text[..offset];
    let line_start = before.rfind('\n').map(|i| i + 1).unwrap_or(0);
    let prefix = before[line_start..].trim_start();
    if !prefix.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    // The cursor must be on a line inside the arm block, not on the match
    // line itself.
    let index = LineIndex::new(text);
    let match_line = index.line_of(arm_span_start.min(text.len()));
    let cursor_line = index.line_of(offset.min(text.len()));
    if cursor_line <= match_line {
        return None;
    }
    let indent = |line: usize| -> usize {
        text.lines()
            .nth(line)
            .map(|content| content.len() - content.trim_start().len())
            .unwrap_or(0)
    };
    if indent(cursor_line) <= indent(match_line) {
        return None;
    }
    let type_name = scrutinee_enum_name(analysis, scrutinee, offset)?;
    let mut items: Vec<CompletionItem> = ast_member_items(&analysis.resolved, &type_name)
        .into_iter()
        .filter(|item| item.kind == Some(CompletionItemKind::ENUM_MEMBER))
        .map(|mut item| {
            item.label = pattern_label(&item.label);
            if qualified_variants {
                item.label = format!("{type_name}.{}", item.label);
            }
            item
        })
        .collect();
    if let Some(symbols) = context.index_members_for_type(&type_name) {
        for symbol in symbols
            .iter()
            .filter(|symbol| symbol.kind == noct_index::SymbolKind::Variant)
        {
            let payload = variant_payload(&symbol.name, &symbol.signature);
            let name = if qualified_variants {
                format!("{type_name}.{}", symbol.name)
            } else {
                symbol.name.clone()
            };
            items.push(variant_item(&name, &payload, VariantStyle::Pattern));
        }
    }
    items.push(CompletionItem {
        label: if qualified_variants {
            "otherwise".to_string()
        } else {
            "_".to_string()
        },
        kind: Some(CompletionItemKind::KEYWORD),
        detail: Some(if qualified_variants {
            "fallback route row".to_string()
        } else {
            "wildcard arm".to_string()
        }),
        ..Default::default()
    });
    dedup_items(&mut items);
    Some(items)
}

/// Match-arm spelling of an enum variant: a payload-less variant is a bare
/// name, a payload variant gets an empty `()` to fill in.
fn pattern_label(member_label: &str) -> String {
    match member_label.split_once('(') {
        Some((name, rest)) if rest == ")" => name.to_string(),
        Some((name, rest)) => {
            let fields = rest
                .strip_suffix(')')
                .map(|inner| {
                    split_top_level(inner, ',')
                        .into_iter()
                        .map(|field| match field.trim().split_once(':') {
                            Some((field_name, _)) => format!("{}: _", field_name.trim()),
                            None => "_".to_string(),
                        })
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            if fields.is_empty() {
                format!("{name}()")
            } else {
                format!("{name}({fields})")
            }
        }
        None => member_label.to_string(),
    }
}

fn scrutinee_enum_name(
    analysis: &AnalysisResult,
    scrutinee: &Expr,
    offset: usize,
) -> Option<String> {
    let text = &analysis.source;
    let span = scrutinee.span();
    if span.end > 0 {
        let probe = span.end - 1;
        let position = LineIndex::new(text).byte_to_position(text, probe);
        if let Some(ty) = find_type_at(&analysis.typed, text, line_position(position)) {
            if let Some(name) = enum_name_of(&ty) {
                return Some(name);
            }
        }
    }
    if let Expr::Ident(name, _) = scrutinee {
        return annotation_type(&analysis.resolved, name, offset);
    }
    None
}

/// The enum a `match` can destructure: unlike [`nominal_name_of`] this keeps
/// the wrapper (`Option<Int>` → `Option`, whose variants are `Some`/`None`).
fn enum_name_of(ty: &Ty) -> Option<String> {
    match ty {
        Ty::Named(name, _) => Some(name.clone()),
        Ty::Option(_) => Some("Option".to_string()),
        Ty::Result(_, _) => Some("Result".to_string()),
        _ => None,
    }
}

// ── Source annotation lookup ───────────────────────────────────────────────

/// Type name from a source annotation for the binding `name` visible at
/// `offset`: `let`/`var` type, struct-literal value, or a parameter type.
/// The candidate with the greatest start before the cursor wins.
fn annotation_type(program: &Program, name: &str, offset: usize) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for item in &program.items {
        collect_item_annotation(item, name, offset, &mut best);
    }
    best.map(|(_, ty)| ty)
}

fn consider(best: &mut Option<(usize, String)>, start: usize, ty: String, offset: usize) {
    if start > offset {
        return;
    }
    if best.as_ref().is_none_or(|(seen, _)| start >= *seen) {
        *best = Some((start, ty));
    }
}

fn collect_item_annotation(
    item: &Item,
    name: &str,
    offset: usize,
    best: &mut Option<(usize, String)>,
) {
    match item {
        Item::Function(decl) => {
            collect_param_annotations(&decl.params, name, decl.span.start, offset, best);
            match &decl.body {
                FunctionBody::Block(block) => collect_block_annotations(block, name, offset, best),
                FunctionBody::Expr(_) => {}
            }
        }
        Item::Task(decl) => {
            collect_param_annotations(&decl.params, name, decl.span.start, offset, best);
            collect_block_annotations(&decl.body, name, offset, best);
        }
        Item::BareDecl(decl) => {
            if let Some(params) = &decl.params {
                collect_param_annotations(params, name, decl.span.start, offset, best);
            }
            collect_block_annotations(&decl.body, name, offset, best);
        }
        Item::Trait(decl) => {
            for member in &decl.members {
                collect_param_annotations(&member.params, name, decl.span.start, offset, best);
            }
        }
        Item::Impl(block) => {
            for method in &block.methods {
                collect_param_annotations(&method.params, name, block.span.start, offset, best);
                if let FunctionBody::Block(body) = &method.body {
                    collect_block_annotations(body, name, offset, best);
                }
            }
        }
        Item::Mod(decl) => {
            for stmt in &decl.items {
                collect_stmt_annotations(stmt, name, offset, best);
            }
        }
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => {
            collect_item_annotation(inner, name, offset, best)
        }
        _ => {}
    }
}

fn collect_param_annotations(
    params: &[Param],
    name: &str,
    start: usize,
    offset: usize,
    best: &mut Option<(usize, String)>,
) {
    for param in params {
        if param.name == name {
            if let Some(ty) = nominal_type(&param.ty) {
                consider(best, start, ty, offset);
            }
        }
    }
}

fn collect_block_annotations(
    block: &Block,
    name: &str,
    offset: usize,
    best: &mut Option<(usize, String)>,
) {
    for stmt in &block.stmts {
        collect_stmt_annotations(stmt, name, offset, best);
    }
}

fn collect_stmt_annotations(
    stmt: &Stmt,
    name: &str,
    offset: usize,
    best: &mut Option<(usize, String)>,
) {
    match stmt {
        Stmt::Let(decl) => {
            if decl.name == name {
                match decl.ty.as_ref().and_then(nominal_type) {
                    Some(ty) => consider(best, decl.span.start, ty, offset),
                    None => {
                        if let Expr::StructLit(lit) = &decl.value {
                            consider(best, decl.span.start, lit.name.clone(), offset);
                        }
                    }
                }
            }
        }
        Stmt::Var(decl) => {
            if decl.name == name {
                match decl.ty.as_ref().and_then(nominal_type) {
                    Some(ty) => consider(best, decl.span.start, ty, offset),
                    None => {
                        if let Expr::StructLit(lit) = &decl.value {
                            consider(best, decl.span.start, lit.name.clone(), offset);
                        }
                    }
                }
            }
        }
        Stmt::Decl(decl) => {
            if decl.name == name {
                if let Expr::StructLit(lit) = &decl.value {
                    consider(best, decl.span.start, lit.name.clone(), offset);
                }
            }
        }
        Stmt::If(decl) => {
            collect_block_annotations(&decl.then_block, name, offset, best);
            for (_, block) in &decl.else_if_clauses {
                collect_block_annotations(block, name, offset, best);
            }
            if let Some(block) = &decl.else_block {
                collect_block_annotations(block, name, offset, best);
            }
        }
        Stmt::While(decl) => collect_block_annotations(&decl.body, name, offset, best),
        Stmt::Loop(decl) => collect_block_annotations(&decl.body, name, offset, best),
        Stmt::For(decl) => collect_block_annotations(&decl.body, name, offset, best),
        Stmt::UiFor(decl) => collect_block_annotations(&decl.body, name, offset, best),
        Stmt::Match(decl) => {
            for arm in &decl.arms {
                match &arm.body {
                    MatchBody::Block(block) => collect_block_annotations(block, name, offset, best),
                    MatchBody::Expr(_) => {}
                }
            }
        }
        Stmt::Unsafe(block) => collect_block_annotations(block, name, offset, best),
        Stmt::Function(decl) => {
            collect_param_annotations(&decl.params, name, decl.span.start, offset, best);
            if let FunctionBody::Block(block) = &decl.body {
                collect_block_annotations(block, name, offset, best);
            }
        }
        Stmt::Task(decl) => {
            collect_param_annotations(&decl.params, name, decl.span.start, offset, best);
            collect_block_annotations(&decl.body, name, offset, best);
        }
        Stmt::BareField(field) => {
            if let (true, Some(ty)) = (field.name == name, nominal_type(&field.ty)) {
                consider(best, field.span.start, ty, offset);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_token_members_complete_only_with_the_provider_import() {
        let source = "import @ui\nfn spacing() -> Space:\n    Space.La";
        let analysis = compiler::analysis::analyze_file("ui.nv", source);
        let items = ui_token_completions(&analysis, source.len()).expect("UI member completion");
        let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, vec!["Large"]);

        let source = "import @ui\nfn render() -> Projection:\n    Projection.Cu";
        let analysis = compiler::analysis::analyze_file("ui.nv", source);
        let items = ui_token_completions(&analysis, source.len()).expect("projection completion");
        let labels: Vec<&str> = items.iter().map(|item| item.label.as_str()).collect();
        assert_eq!(labels, vec!["Custom"]);

        let source = "fn spacing() -> Space:\n    Space.La";
        let analysis = compiler::analysis::analyze_file("ui.nv", source);
        assert!(ui_token_completions(&analysis, source.len()).is_none());
    }

    #[test]
    fn ui_components_and_properties_use_compiler_provider_metadata() {
        let source = "import @ui\nsurface View:\n    col()";
        let analysis = compiler::analysis::analyze_file("ui.nv", source);
        let offset = source.find("col").expect("component name");
        let items = ui_provider_completions(&analysis, offset).expect("component completion");
        assert!(
            items.iter().any(|item| item.label == "column"),
            "component completion should include the provider's `column` form"
        );

        let source = "import @ui\nsurface View:\n    button(la)";
        let analysis = compiler::analysis::analyze_file("ui.nv", source);
        let offset = source.find(')').expect("argument close");
        let items = ui_provider_completions(&analysis, offset).expect("property completion");
        assert_eq!(
            items
                .iter()
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>(),
            vec!["label"]
        );

        let source = "surface View:\n    col()";
        let analysis = compiler::analysis::analyze_file("ui.nv", source);
        let offset = source.find("col").expect("component name");
        assert!(ui_provider_completions(&analysis, offset).is_none());
    }

    #[test]
    fn ui_event_completions_follow_the_enclosing_component_contract() {
        let source = "import @ui\nsurface View:\n    button(label: \"Open\"):\n        on tap [](_event):\n            1\n";
        let analysis = compiler::analysis::analyze_file("ui.nv", source);
        let offset = source.find("tap").expect("event name") + 2;
        let items = ui_provider_completions(&analysis, offset).expect("event completion");
        assert_eq!(
            items
                .iter()
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>(),
            vec!["tap"]
        );
    }

    #[test]
    fn member_context_splits_base_and_partial() {
        let text = "user.na";
        let context = member_context(text, text.len()).expect("member context");
        assert_eq!(context.base, "user");
        assert_eq!(context.partial, "na");
        assert_eq!(context.base_end, 4);

        let text = "user.";
        let context = member_context(text, text.len()).expect("member context");
        assert_eq!(context.base, "user");
        assert_eq!(context.partial, "");

        let text = "color::Re";
        let context = member_context(text, text.len()).expect("member context");
        assert_eq!(context.base, "color");
        assert_eq!(context.partial, "Re");

        // Not a member context.
        assert!(member_context("let x: 1", 8).is_none());
        assert!(member_context("a + b", 5).is_none());
    }

    #[test]
    fn annotation_lookup_prefers_the_nearest_binding_before_the_cursor() {
        let source = "derive paint(user: User):\n    let user: Admin <- Admin {}\n    user.\n";
        let program = compiler::analysis::parse_resolved(source);
        let offset = source.find("user.").expect("member use");
        assert_eq!(
            annotation_type(&program, "user", offset).as_deref(),
            Some("Admin")
        );
        // Before the second binding the parameter wins.
        let offset = source.find("derive paint").expect("function line") + 6;
        assert_eq!(
            annotation_type(&program, "user", offset).as_deref(),
            Some("User")
        );
    }

    #[test]
    fn variant_payload_splits_top_level_types() {
        assert_eq!(
            variant_payload("Some", "Some(value: Int)"),
            vec!["value: Int"]
        );
        assert_eq!(
            variant_payload("Pair", "Pair(first: Int, second: Option<String>)"),
            vec!["first: Int", "second: Option<String>"]
        );
        assert!(variant_payload("None", "None").is_empty());
    }

    #[test]
    fn ast_members_include_fields_variants_and_extend_methods() {
        let source = concat!(
            "archetype Point:\n    x: Int\n    y: Int\n",
            "state Shape:\n    Circle(radius: Int)\n    Empty\n",
            "extend Point:\n    norm() -> Int: 1\n",
        );
        let program = compiler::analysis::parse_resolved(source);
        let members = ast_member_items(&program, "Point");
        let labels: Vec<&str> = members.iter().map(|item| item.label.as_str()).collect();
        assert!(labels.contains(&"x"), "fields: {labels:?}");
        assert!(labels.contains(&"norm"), "impl methods: {labels:?}");
        let variants = ast_member_items(&program, "Shape");
        let labels: Vec<&str> = variants.iter().map(|item| item.label.as_str()).collect();
        assert!(
            labels.contains(&"Circle(radius: Int)"),
            "variants: {labels:?}"
        );
        assert!(labels.contains(&"Empty()"), "variants: {labels:?}");
    }

    #[test]
    fn pattern_labels_keep_named_payload_fields_and_hide_types() {
        assert_eq!(pattern_label("Empty()"), "Empty");
        assert_eq!(pattern_label("Circle(radius: Int)"), "Circle(radius: _)");
        assert_eq!(pattern_label("Bare"), "Bare");
    }

    #[test]
    fn return_type_reads_the_signature_tail() {
        assert_eq!(
            return_type_from_signature("derive make() -> User").as_deref(),
            Some("User")
        );
        assert_eq!(
            return_type_from_signature("shift find() -> Option<User>").as_deref(),
            Some("Option")
        );
        assert!(return_type_from_signature("derive nothing()").is_none());
    }
}
