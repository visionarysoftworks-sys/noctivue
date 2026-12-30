//! Symbol requests: document outline and workspace symbol search.
//!
//! Boundary: turns compiler ASTs (or nestpkg line scans) into LSP
//! `DocumentSymbol`s, and index entries into `SymbolInformation`. The index
//! itself is workspace state; this module only queries it.

use compiler::analysis::{name_span_in, parse_resolved};
use lsp_server::Request;
use lsp_types::*;

use crate::convert::span_to_range;
use crate::nestpkg;
use crate::worker::RequestContext;

impl RequestContext {
    pub(crate) fn handle_document_symbols(&mut self, req: Request) {
        let params: DocumentSymbolParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid document symbols params: {error}"));
                return;
            }
        };
        let uri = params.text_document.uri;
        let result = self
            .text_at(&uri)
            .map(|text| {
                if nestpkg::is_nestpkg_uri(&uri) {
                    return nestpkg::document_symbols(&uri, &text);
                }
                document_symbols(&text)
            })
            .unwrap_or_default();
        self.send_value(req.id, result);
    }

    pub(crate) fn handle_workspace_symbols(&mut self, req: Request) {
        let params: WorkspaceSymbolParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid workspace symbols params: {error}"));
                return;
            }
        };
        let query = params.query;
        let mut result = Vec::new();
        match self.index_symbols(&query) {
            // Index-backed: covers files that were never opened.
            Some(symbols) => {
                for symbol in &symbols {
                    if let Some(info) = self.symbol_information(symbol) {
                        result.push(info);
                    }
                }
            }
            // Index not ready yet: keep the open-document scan.
            None => {
                let query = query.to_lowercase();
                for snapshot in self.open_snapshots() {
                    for symbol in document_symbols_for_uri(&snapshot.uri, &snapshot.text) {
                        if symbol.name.to_lowercase().contains(&query) {
                            result.push(SymbolInformation {
                                name: symbol.name,
                                kind: symbol.kind,
                                tags: None,
                                deprecated: None,
                                location: Location::new(snapshot.uri.clone(), symbol.range),
                                container_name: None,
                            });
                        }
                    }
                }
            }
        }
        self.send_value(req.id, result);
    }

    /// LSP location for one index symbol. The range covers the declared name
    /// when it can be found in the file, else the whole declaration.
    pub(crate) fn location_for_symbol(&self, symbol: &noct_index::Symbol) -> Option<Location> {
        let (uri, text) = self.target_source(&symbol.path)?;
        let range = span_to_range(&text, &name_span_in(&text, &symbol.span, &symbol.name));
        Some(Location::new(uri, range))
    }

    #[allow(deprecated)] // `SymbolInformation::deprecated` has no replacement yet here.
    pub(crate) fn symbol_information(
        &self,
        symbol: &noct_index::Symbol,
    ) -> Option<SymbolInformation> {
        Some(SymbolInformation {
            name: symbol.name.clone(),
            kind: index_symbol_kind(symbol.kind),
            tags: None,
            deprecated: None,
            location: self.location_for_symbol(symbol)?,
            container_name: symbol.container.clone(),
        })
    }
}

fn document_symbols(text: &str) -> Vec<DocumentSymbol> {
    let program = parse_resolved(text);
    let mut symbols = Vec::new();
    for import in &program.imports {
        let name = import
            .alias
            .clone()
            .or_else(|| import.path.last().cloned())
            .unwrap_or_else(|| import.path.join("."));
        symbols.push(ast_symbol(
            text,
            &name,
            SymbolKind::MODULE,
            &import.span,
            &import.span,
            None,
            Vec::new(),
        ));
    }
    append_item_symbols(text, &program.items, &mut symbols);
    symbols
}

fn document_symbols_for_uri(uri: &Uri, text: &str) -> Vec<DocumentSymbol> {
    if nestpkg::is_nestpkg_uri(uri) {
        nestpkg::document_symbols(uri, text)
    } else {
        document_symbols(text)
    }
}

fn ast_symbol(
    text: &str,
    name: &str,
    kind: SymbolKind,
    range_span: &compiler::diagnostics::Span,
    selection_span: &compiler::diagnostics::Span,
    detail: Option<String>,
    children: Vec<DocumentSymbol>,
) -> DocumentSymbol {
    DocumentSymbol {
        name: name.to_string(),
        detail,
        kind,
        tags: None,
        deprecated: None,
        range: span_to_range(text, range_span),
        selection_range: span_to_range(text, selection_span),
        children: if children.is_empty() {
            None
        } else {
            Some(children)
        },
    }
}

fn append_item_symbols(
    text: &str,
    items: &[compiler::ast::Item],
    symbols: &mut Vec<DocumentSymbol>,
) {
    use compiler::ast::Item;
    for item in items {
        match item {
            Item::BareDecl(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::OBJECT,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                None,
                Vec::new(),
            )),
            Item::UiModel(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::STRUCT,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                None,
                Vec::new(),
            )),
            Item::UiPulse(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::FUNCTION,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                Some(function_detail(&decl.params, decl.return_ty.as_ref())),
                Vec::new(),
            )),
            Item::UiSurface(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::CLASS,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                Some(function_detail(&decl.params, None)),
                Vec::new(),
            )),
            Item::UiBind(_) => {}
            Item::Function(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::FUNCTION,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                Some(function_detail(&decl.params, decl.return_ty.as_ref())),
                Vec::new(),
            )),
            Item::Task(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::EVENT,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                Some(function_detail(&decl.params, None)),
                Vec::new(),
            )),
            Item::Struct(decl) => {
                let children = decl
                    .fields
                    .iter()
                    .map(|field| {
                        ast_symbol(
                            text,
                            &field.name,
                            SymbolKind::FIELD,
                            &field.span,
                            &name_span_in(text, &field.span, &field.name),
                            Some(compiler::ast::type_expr_to_string(&field.ty)),
                            Vec::new(),
                        )
                    })
                    .collect();
                symbols.push(ast_symbol(
                    text,
                    &decl.name,
                    SymbolKind::STRUCT,
                    &decl.span,
                    &name_span_in(text, &decl.span, &decl.name),
                    None,
                    children,
                ));
            }
            Item::Enum(decl) => {
                let children = decl
                    .variants
                    .iter()
                    .map(|variant| {
                        ast_symbol(
                            text,
                            &variant.name,
                            SymbolKind::ENUM_MEMBER,
                            &variant.span,
                            &name_span_in(text, &variant.span, &variant.name),
                            None,
                            Vec::new(),
                        )
                    })
                    .collect();
                symbols.push(ast_symbol(
                    text,
                    &decl.name,
                    SymbolKind::ENUM,
                    &decl.span,
                    &name_span_in(text, &decl.span, &decl.name),
                    None,
                    children,
                ));
            }
            Item::Trait(decl) => {
                let children = decl
                    .members
                    .iter()
                    .map(|member| {
                        ast_symbol(
                            text,
                            &member.name,
                            SymbolKind::METHOD,
                            &member.span,
                            &name_span_in(text, &member.span, &member.name),
                            Some(function_detail(&member.params, member.return_ty.as_ref())),
                            Vec::new(),
                        )
                    })
                    .collect();
                symbols.push(ast_symbol(
                    text,
                    &decl.name,
                    SymbolKind::INTERFACE,
                    &decl.span,
                    &name_span_in(text, &decl.span, &decl.name),
                    None,
                    children,
                ));
            }
            Item::Impl(decl) => {
                let type_name = compiler::ast::type_expr_to_string(&decl.ty);
                let children = decl
                    .methods
                    .iter()
                    .map(|method| {
                        ast_symbol(
                            text,
                            &method.name,
                            SymbolKind::METHOD,
                            &method.span,
                            &name_span_in(text, &method.span, &method.name),
                            Some(function_detail(&method.params, method.return_ty.as_ref())),
                            Vec::new(),
                        )
                    })
                    .collect();
                symbols.push(ast_symbol(
                    text,
                    &format!("impl {type_name}"),
                    SymbolKind::OBJECT,
                    &decl.span,
                    &decl.ty.span(),
                    None,
                    children,
                ));
            }
            Item::Const(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::CONSTANT,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                Some(
                    decl.ty
                        .as_ref()
                        .map(compiler::ast::type_expr_to_string)
                        .unwrap_or_else(|| "inferred".to_string()),
                ),
                Vec::new(),
            )),
            Item::Alias(alias) => symbols.push(ast_symbol(
                text,
                &alias.name,
                SymbolKind::TYPE_PARAMETER,
                &alias.span,
                &name_span_in(text, &alias.span, &alias.name),
                Some(format!(
                    "alias: {}",
                    compiler::ast::type_expr_to_string(&alias.target)
                )),
                Vec::new(),
            )),
            Item::Static(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::VARIABLE,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                Some(format!(
                    "static{} {}",
                    if decl.mutable { " mut" } else { "" },
                    compiler::ast::type_expr_to_string(&decl.ty)
                )),
                Vec::new(),
            )),
            Item::Mod(decl) => symbols.push(ast_symbol(
                text,
                &decl.name,
                SymbolKind::MODULE,
                &decl.span,
                &name_span_in(text, &decl.span, &decl.name),
                None,
                Vec::new(),
            )),
            Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => {
                append_item_symbols(text, std::slice::from_ref(inner), symbols)
            }
            Item::ReExport(import) => {
                let name = import
                    .alias
                    .clone()
                    .or_else(|| import.path.last().cloned())
                    .unwrap_or_else(|| import.path.join("."));
                symbols.push(ast_symbol(
                    text,
                    &name,
                    SymbolKind::MODULE,
                    &import.span,
                    &import.span,
                    None,
                    Vec::new(),
                ));
            }
            Item::Derive(_) | Item::ExportAll(_) | Item::ExportAllExcept(_) => {}
        }
    }
}

fn function_detail(
    params: &[compiler::ast::Param],
    return_ty: Option<&compiler::ast::TypeExpr>,
) -> String {
    let params = params
        .iter()
        .map(|param| {
            format!(
                "{}: {}",
                param.name,
                compiler::ast::type_expr_to_string(&param.ty)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    match return_ty {
        Some(ty) => format!("({params}) -> {}", compiler::ast::type_expr_to_string(ty)),
        None => format!("({params})"),
    }
}

/// Index symbol kind → LSP symbol kind (workspace symbols).
fn index_symbol_kind(kind: noct_index::SymbolKind) -> SymbolKind {
    use noct_index::SymbolKind as IndexKind;
    match kind {
        IndexKind::Function => SymbolKind::FUNCTION,
        IndexKind::Component => SymbolKind::CLASS,
        IndexKind::Task => SymbolKind::EVENT,
        IndexKind::Struct => SymbolKind::STRUCT,
        IndexKind::Field => SymbolKind::FIELD,
        IndexKind::Enum => SymbolKind::ENUM,
        IndexKind::Variant => SymbolKind::ENUM_MEMBER,
        IndexKind::Trait => SymbolKind::INTERFACE,
        IndexKind::Method => SymbolKind::METHOD,
        IndexKind::Impl => SymbolKind::OBJECT,
        IndexKind::Const => SymbolKind::CONSTANT,
        IndexKind::Static => SymbolKind::VARIABLE,
        IndexKind::Mod => SymbolKind::MODULE,
        IndexKind::Import | IndexKind::ReExport => SymbolKind::MODULE,
        IndexKind::Other => SymbolKind::OBJECT,
    }
}

#[cfg(test)]
mod index_kind_tests {
    use super::*;

    #[test]
    fn index_symbol_kinds_map_to_lsp_kinds() {
        assert_eq!(
            index_symbol_kind(noct_index::SymbolKind::Struct),
            SymbolKind::STRUCT
        );
        assert_eq!(
            index_symbol_kind(noct_index::SymbolKind::Variant),
            SymbolKind::ENUM_MEMBER
        );
        assert_eq!(
            index_symbol_kind(noct_index::SymbolKind::Trait),
            SymbolKind::INTERFACE
        );
        assert_eq!(
            index_symbol_kind(noct_index::SymbolKind::Import),
            SymbolKind::MODULE
        );
    }
}
