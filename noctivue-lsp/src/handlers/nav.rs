//! Navigation requests: hover, definition, type definition and
//! implementation.
//!
//! Boundary: answers "what is this / where is it declared". All positions are
//! UTF-16 LSP positions converted through `convert` and the compiler's own
//! protocol-neutral analysis; this module only adapts results into LSP
//! values.

use compiler::analysis::{
    collect_impl_spans, definition_name_span, find_cross_file_target, find_definition_at,
    find_item_span, find_trait_context, find_type_at, get_hover, hover_cross_file_at, name_span_in,
    nominal_name_of, parse_resolved,
};
use lsp_server::Request;
use lsp_types::*;

use crate::convert::{hover_to_lsp, identifier_at, line_position, span_to_range, uri_to_fs_path};
use crate::nestpkg;
use crate::server::ServerState;
use crate::workspace::package_roots_for;

impl ServerState {
    pub(crate) fn handle_hover(&mut self, req: Request) {
        let params: HoverParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid hover params: {error}"));
                return;
            }
        };
        let uri = params.text_document_position_params.text_document.uri;
        let position = params.text_document_position_params.position;

        if nestpkg::is_nestpkg_uri(&uri) {
            let result = self
                .text_at(&uri)
                .and_then(|text| nestpkg::get_hover(&uri, text, position));
            self.send_value(req.id, result);
            return;
        }
        let result = self.cached_analysis(&uri).and_then(|analysis| {
            // noctivue-analyzer: hover reuses the import-aware analysis
            // cached at the last open/change, so `path:` deps don't
            // produce false unknowns at the hovered call site. Single-file
            // first; an imported name falls through to the cross-file card,
            // which names the defining file (a hover that cannot say where
            // a name comes from is half an answer for an import).
            let label = uri
                .as_str()
                .rsplit('/')
                .next()
                .unwrap_or("untitled.nv")
                .to_string();
            let position = line_position(position);
            get_hover(
                &analysis.resolved,
                &analysis.typed,
                &analysis.source,
                position,
                &label,
            )
            .or_else(|| {
                let disk = uri_to_fs_path(uri.as_str())?;
                hover_cross_file_at(
                    &disk,
                    &analysis.resolved,
                    &analysis.source,
                    position,
                    &package_roots_for(&uri),
                )
            })
            .map(|hover| hover_to_lsp(&analysis.source, hover))
        });

        self.send_value(req.id, result);
    }

    pub(crate) fn handle_definition(&mut self, req: Request) {
        let params: GotoDefinitionParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid definition params: {error}"));
                return;
            }
        };
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .clone();
        // nestpkg files have no cross-file definitions: return null
        // instead of running the `.nv` resolver on manifest text.
        if nestpkg::is_nestpkg_uri(&uri) {
            self.send_ok(req.id, serde_json::Value::Null);
            return;
        }
        let position = params.text_document_position_params.position;

        let result = self.cached_analysis(&uri).and_then(|analysis| {
            // noctivue-analyzer: goto reuses the cached import-aware
            // analysis; targets are name-only spans (see
            // `definition_name_span`). Cross-file (imports, flat dep uses,
            // stdlib) resolves through the module graph before falling
            // back to same-file.
            let roots = package_roots_for(&uri);
            let text = analysis.source.clone();
            let single = find_definition_at(
                &analysis.resolved,
                &analysis.typed,
                &analysis.source,
                line_position(position),
            );
            let ident = identifier_at(&text, position);
            // Cross-file first for imports and unknown names; same-file
            // locals/fields/variants never leave the file.
            let cross_first = match (&single, &ident) {
                (Some(def), _) => {
                    matches!(def.kind, compiler::analysis::DefinitionKind::Import)
                }
                (None, Some(_)) => true,
                (None, None) => false,
            };
            if cross_first {
                if let Some(name) = ident {
                    if let Some(loc) =
                        self.cross_file_location(&uri, &analysis.resolved, &name, &roots)
                    {
                        return Some(loc);
                    }
                }
            }
            if let Some(def) = single {
                let name_span = definition_name_span(&analysis.source, &def);
                return Some(Location::new(
                    uri.clone(),
                    span_to_range(&analysis.source, &name_span),
                ));
            }
            None
        });

        // Index fallback: the graph could not see the target (for example a
        // package only reachable through the workspace index), but the index
        // may know the name through its import edges.
        match result {
            Some(location) => self.send_value(req.id, location),
            None => {
                let locations = self.index_definition_locations(&uri, position);
                if locations.is_empty() {
                    self.send_ok(req.id, serde_json::Value::Null);
                } else {
                    self.send_value(req.id, locations);
                }
            }
        }
    }

    pub(crate) fn handle_type_definition(&mut self, req: Request) {
        let params: GotoDefinitionParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid typeDefinition params: {error}"));
                return;
            }
        };
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .clone();
        if nestpkg::is_nestpkg_uri(&uri) {
            self.send_ok(req.id, serde_json::Value::Null);
            return;
        }
        let position = params.text_document_position_params.position;
        let result = self.cached_analysis(&uri).and_then(|analysis| {
            let roots = package_roots_for(&uri);
            let text = analysis.source.clone();
            // Expression type first (`user.name` → field type).
            let mut nominal = find_type_at(&analysis.typed, &text, line_position(position))
                .and_then(|ty| nominal_name_of(&ty));
            // Fallback: cursor on a type name itself (`User` in `-> User`).
            if nominal.is_none() {
                if let Some(ident) = identifier_at(&text, position) {
                    let is_type =
                        find_item_span(&analysis.resolved, &ident).is_some_and(|(kind, _, _)| {
                            matches!(
                                kind,
                                compiler::analysis::DefinitionKind::Struct
                                    | compiler::analysis::DefinitionKind::Enum
                                    | compiler::analysis::DefinitionKind::Trait
                            )
                        });
                    if is_type {
                        nominal = Some(ident);
                    }
                }
            }
            let name = nominal?;
            // Same-file first, then graph (deps, vendor/, stdlib).
            if let Some((_, span, _)) = find_item_span(&analysis.resolved, &name) {
                let range = span_to_range(&text, &name_span_in(&text, &span, &name));
                return Some(Location::new(uri.clone(), range));
            }
            self.cross_file_location(&uri, &analysis.resolved, &name, &roots)
        });
        // Index fallback, same contract as definition: only when the graph
        // found nothing.
        match result {
            Some(location) => self.send_value(req.id, location),
            None => {
                let locations = self.index_definition_locations(&uri, position);
                if locations.is_empty() {
                    self.send_ok(req.id, serde_json::Value::Null);
                } else {
                    self.send_value(req.id, locations);
                }
            }
        }
    }

    pub(crate) fn handle_implementation(&mut self, req: Request) {
        let params: GotoDefinitionParams = match serde_json::from_value(req.params) {
            Ok(params) => params,
            Err(error) => {
                self.send_error(req.id, format!("Invalid implementation params: {error}"));
                return;
            }
        };
        let uri = params
            .text_document_position_params
            .text_document
            .uri
            .clone();
        if nestpkg::is_nestpkg_uri(&uri) {
            self.send_ok(req.id, serde_json::Value::Null);
            return;
        }
        let position = params.text_document_position_params.position;
        let result: Vec<Location> = self
            .cached_analysis(&uri)
            .map(|analysis| {
                let roots = package_roots_for(&uri);
                let text = analysis.source.clone();
                let ident = identifier_at(&text, position).unwrap_or_default();
                let Some((trait_name, method)) =
                    find_trait_context(&analysis.resolved, &text, line_position(position), &ident)
                else {
                    return Vec::new();
                };
                let mut out = Vec::new();
                // Same-file impls.
                for span in
                    collect_impl_spans(&analysis.resolved, &text, &trait_name, method.as_deref())
                {
                    out.push(Location::new(uri.clone(), span_to_range(&text, &span)));
                }
                // Cross-file impls across the graph closure.
                out.extend(self.cross_file_impls(&uri, &trait_name, method.as_deref(), &roots));
                out
            })
            .unwrap_or_default();
        self.send_value(req.id, result);
    }

    /// Resolve `ident` through the module graph to a Location in another
    /// file (imports, flat dep uses, stdlib). Returns `None` when the name
    /// is same-file or unresolvable. Open documents shadow disk reads so
    /// unsaved edits still jump correctly.
    fn cross_file_location(
        &self,
        from_uri: &Uri,
        program: &compiler::ast::Program,
        ident: &str,
        roots: &[std::path::PathBuf],
    ) -> Option<Location> {
        let from_disk = uri_to_fs_path(from_uri.as_str())?;
        if !from_disk.is_file() {
            return None;
        }
        let (target_path, item) = find_cross_file_target(&from_disk, program, ident, roots)?;
        let (target_uri, target_text) = self.target_source(&target_path)?;
        match item {
            Some(item_name) => {
                let target_program = parse_resolved(&target_text);
                let (_, span, _) = find_item_span(&target_program, &item_name)?;
                let range =
                    span_to_range(&target_text, &name_span_in(&target_text, &span, &item_name));
                Some(Location::new(target_uri, range))
            }
            // `import pkg` (bare module, no item): jump to file start.
            None => Some(Location::new(
                target_uri,
                Range::new(Position::new(0, 0), Position::new(0, 0)),
            )),
        }
    }

    /// All cross-file `impl Trait` method locations (excludes the current file).
    fn cross_file_impls(
        &self,
        from_uri: &Uri,
        trait_name: &str,
        method: Option<&str>,
        roots: &[std::path::PathBuf],
    ) -> Vec<Location> {
        let Some(from_disk) = uri_to_fs_path(from_uri.as_str()) else {
            return Vec::new();
        };
        let Ok(graph) = compiler::modules::ModuleGraph::load_with(&[from_disk.clone()], roots)
        else {
            return Vec::new();
        };
        let canonical = from_disk.canonicalize().unwrap_or(from_disk);
        let mut out = Vec::new();
        for file in &graph.files {
            if file.path == canonical {
                continue;
            }
            let (uri, text) = match self.target_source(&file.path) {
                Some(target) => target,
                None => continue,
            };
            let program = parse_resolved(&text);
            for span in collect_impl_spans(&program, &text, trait_name, method) {
                out.push(Location::new(uri.clone(), span_to_range(&text, &span)));
            }
        }
        out
    }

    /// Definition fallback for the open document at `uri`: resolve the word
    /// under the cursor through the index's import closure. Empty when the
    /// index is absent or knows nothing.
    fn index_definition_locations(&self, uri: &Uri, position: Position) -> Vec<Location> {
        let Some(from) = uri_to_fs_path(uri.as_str()) else {
            return Vec::new();
        };
        let Some(text) = self.text_at(uri) else {
            return Vec::new();
        };
        let Some(name) = identifier_at(text, position) else {
            return Vec::new();
        };
        match self.workspace.index_definitions(&name, &from) {
            Some(symbols) => symbols
                .iter()
                .filter_map(|symbol| self.location_for_symbol(symbol))
                .collect(),
            None => Vec::new(),
        }
    }
}
