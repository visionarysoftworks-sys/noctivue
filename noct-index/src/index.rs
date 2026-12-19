//! The workspace index: per-file entries, import edges and queries.
//!
//! Building is a bounded scan (see [`IndexOptions`]) followed by one
//! [`ModuleGraph`] load used only to resolve import declarations. Every file is
//! then indexed from its own pre-link AST, so a symbol never loses the file
//! that declared it. A file the graph could not reach is still indexed, with
//! its imports unresolved.
//!
//! All query results are deterministic: files are ordered by path and symbols
//! by path, then span.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

use compiler::ast::Program;
use compiler::diagnostics::DiagnosticSink;
use compiler::modules::ModuleGraph;
use compiler::{lexer, parser};

use crate::discover;
use crate::symbol::{extract_symbols, symbol_order, Symbol};

/// Options for one index build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexOptions {
    /// Files or directories to scan. Directories are walked recursively for
    /// `*.nv`. A root that cannot be read is an error; individual files that
    /// vanish during the scan are counted as skipped.
    pub roots: Vec<PathBuf>,
    /// Extra package roots handed to [`ModuleGraph::load_with`] (content store,
    /// `path:` dependencies, ...).
    pub package_roots: Vec<PathBuf>,
    /// Directory-name excludes. A name matches when it equals the pattern, is
    /// a prefix of it, or matches it as a shell-style glob (`*`, `?`).
    /// Matching is case-sensitive on every platform.
    pub excludes: Vec<String>,
    /// Upper bound on the number of files indexed in one build. `0` indexes
    /// nothing. Files past the bound are counted in
    /// [`BuildReport::files_skipped`] and set [`BuildReport::truncated`].
    pub max_files: usize,
}

impl Default for IndexOptions {
    fn default() -> Self {
        IndexOptions {
            roots: Vec::new(),
            package_roots: Vec::new(),
            excludes: vec![
                String::from(".noct"),
                String::from("target"),
                String::from("node_modules"),
                String::from(".git"),
                String::from("vendor"),
            ],
            max_files: 500,
        }
    }
}

/// What one build did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildReport {
    /// Number of files stored in the index.
    pub files_indexed: usize,
    /// Number of discovered `*.nv` files not stored: those past `max_files`
    /// plus files that could not be read.
    pub files_skipped: usize,
    /// True when `max_files` dropped at least one discovered file.
    pub truncated: bool,
}

/// One import declaration as written in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportEdge {
    /// Import path segments, e.g. `["math-utils", "shapes"]`.
    pub path: Vec<String>,
    /// Explicit `as` alias, if any.
    pub alias: Option<String>,
    /// Module file the import resolved to, when the module graph could
    /// resolve it. An item import (`import m::item`) resolves to `m`.
    pub resolved: Option<PathBuf>,
}

/// Everything the index knows about one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Canonical file path (the path as given when canonicalization failed).
    pub path: PathBuf,
    /// FNV-1a 64-bit hash of the file's source bytes.
    pub content_hash: u64,
    /// Nearest ancestor directory containing `nestpkg.nvpm`, if any.
    pub package_root: Option<PathBuf>,
    /// Symbols declared in this file, ordered by span.
    pub symbols: Vec<Symbol>,
    /// Imports declared in this file, in source order.
    pub imports: Vec<ImportEdge>,
}

/// In-memory workspace symbol index.
///
/// Files are keyed by canonical path; iteration and every query are ordered
/// deterministically.
#[derive(Debug, Clone, Default)]
pub struct Index {
    files: BTreeMap<PathBuf, FileEntry>,
    /// Last known import resolutions, keyed by (importer, import path).
    /// Consulted by [`Index::update_file`], which never reloads the graph.
    resolutions: HashMap<(PathBuf, Vec<String>), Option<PathBuf>>,
}

impl Index {
    /// An empty index.
    pub fn new() -> Self {
        Index::default()
    }

    /// Scan `options.roots`, parse every discovered file and resolve imports
    /// through one module graph load.
    ///
    /// The returned report describes the scan; the index is the second half of
    /// the tuple. A graph load failure does not fail the build: files are still
    /// indexed from their ASTs, with unresolved imports.
    ///
    /// # Errors
    ///
    /// A configured root that cannot be read is an error. Individual files
    /// that disappear or cannot be read between the scan and the read are
    /// counted as skipped instead.
    pub fn build(options: &IndexOptions) -> Result<(Index, BuildReport), String> {
        let discovered = discover::discover_files(&options.roots, &options.excludes)?;
        let truncated = discovered.len() > options.max_files;
        let mut files_skipped = discovered.len().saturating_sub(options.max_files);
        let indexed_paths: Vec<PathBuf> = discovered.into_iter().take(options.max_files).collect();

        let mut sources: Vec<(PathBuf, String)> = Vec::new();
        for path in indexed_paths {
            match fs::read_to_string(&path) {
                Ok(source) => sources.push((path, source)),
                Err(_) => files_skipped += 1,
            }
        }

        let graph = if sources.is_empty() {
            None
        } else {
            let roots: Vec<PathBuf> = sources.iter().map(|(path, _)| path.clone()).collect();
            ModuleGraph::load_with(&roots, &options.package_roots).ok()
        };

        let mut index = Index::new();
        for (path, source) in sources {
            let program = parse_source(&source);
            let symbols = extract_symbols(&path, &source, &program);
            let mut imports = Vec::new();
            for import in &program.imports {
                let resolved = match graph.as_ref() {
                    Some(graph) => graph
                        .files
                        .iter()
                        .find(|file| file.path == path)
                        .and_then(|file| graph.resolve_import_decl(file, import))
                        .map(|(target, _item)| target),
                    None => None,
                };
                index
                    .resolutions
                    .insert((path.clone(), import.path.clone()), resolved.clone());
                imports.push(ImportEdge {
                    path: import.path.clone(),
                    alias: import.alias.clone(),
                    resolved,
                });
            }
            let entry = FileEntry {
                path: path.clone(),
                content_hash: content_hash(source.as_bytes()),
                package_root: package_root_for(&path),
                symbols,
                imports,
            };
            index.files.insert(path, entry);
        }
        let report = BuildReport {
            files_indexed: index.files.len(),
            files_skipped,
            truncated,
        };
        Ok((index, report))
    }

    /// Every indexed file, ordered by path.
    pub fn files(&self) -> Vec<&FileEntry> {
        self.files.values().collect()
    }

    /// One indexed file, if `path` is in the index.
    pub fn file(&self, path: &Path) -> Option<&FileEntry> {
        self.files.get(&canonical_key(path))
    }

    /// Symbols named `name` visible from `from`.
    ///
    /// File-local declarations come first and shadow imports: when the file
    /// declares the name at all, only those symbols are returned. Otherwise the
    /// exported symbols of imported modules are searched breadth-first through
    /// resolved import edges (cycle-safe), in import order.
    pub fn definition(&self, name: &str, from: &Path) -> Vec<&Symbol> {
        let Some(entry) = self.files.get(&canonical_key(from)) else {
            return Vec::new();
        };
        let local: Vec<&Symbol> = entry
            .symbols
            .iter()
            .filter(|symbol| symbol.name == name)
            .collect();
        if !local.is_empty() {
            return local;
        }
        let mut found: Vec<&Symbol> = Vec::new();
        let mut visited: BTreeSet<PathBuf> = BTreeSet::new();
        let mut queue: Vec<PathBuf> = entry
            .imports
            .iter()
            .filter_map(|edge| edge.resolved.clone())
            .collect();
        while !queue.is_empty() {
            let mut next = Vec::new();
            for target in queue.drain(..) {
                if !visited.insert(target.clone()) {
                    continue;
                }
                let Some(target_entry) = self.files.get(&target) else {
                    continue;
                };
                for symbol in &target_entry.symbols {
                    if symbol.name != name || !symbol.exported {
                        continue;
                    }
                    if found
                        .iter()
                        .any(|seen| seen.path == symbol.path && seen.span == symbol.span)
                    {
                        continue;
                    }
                    found.push(symbol);
                }
                for edge in &target_entry.imports {
                    if let Some(resolved) = &edge.resolved {
                        next.push(resolved.clone());
                    }
                }
            }
            queue = next;
        }
        found.sort_by(|a, b| symbol_order(a, b));
        found
    }

    /// Workspace-wide search by name prefix, ordered by path then span.
    pub fn symbols(&self, prefix: &str) -> Vec<&Symbol> {
        let mut found: Vec<&Symbol> = self
            .files
            .values()
            .flat_map(|entry| entry.symbols.iter())
            .filter(|symbol| symbol.name.starts_with(prefix))
            .collect();
        found.sort_by(|a, b| symbol_order(a, b));
        found
    }

    /// Symbols declared in one file, ordered by span (the outline tree,
    /// flattened; nesting is expressed by [`Symbol::container`]).
    pub fn document_symbols(&self, path: &Path) -> Vec<&Symbol> {
        let Some(entry) = self.files.get(&canonical_key(path)) else {
            return Vec::new();
        };
        let mut found: Vec<&Symbol> = entry.symbols.iter().collect();
        found.sort_by(|a, b| symbol_order(a, b));
        found
    }

    /// Every symbol whose container is `container`, ordered by path then span.
    ///
    /// Containers are structs (fields), enums (variants), traits (members),
    /// impl target types (methods) and modules (nested items).
    pub fn members(&self, container: &str) -> Vec<&Symbol> {
        let mut found: Vec<&Symbol> = self
            .files
            .values()
            .flat_map(|entry| entry.symbols.iter())
            .filter(|symbol| symbol.container.as_deref() == Some(container))
            .collect();
        found.sort_by(|a, b| symbol_order(a, b));
        found
    }

    /// Files that directly import `path`, ordered by path (reverse
    /// dependencies, one level deep).
    pub fn importers(&self, path: &Path) -> Vec<&Path> {
        let key = canonical_key(path);
        self.files
            .values()
            .filter(|entry| {
                entry
                    .imports
                    .iter()
                    .any(|edge| edge.resolved.as_deref() == Some(key.as_path()))
            })
            .map(|entry| entry.path.as_path())
            .collect()
    }

    /// Re-read and re-parse one file, replacing its entry.
    ///
    /// Returns an empty vector when the file is unreadable or its content hash
    /// is unchanged. Otherwise returns the changed file first, followed by its
    /// reverse-dependency importers breadth-first (each level ordered by
    /// path), so callers know what else to re-check.
    ///
    /// What is recomputed: the file's source hash, symbols, import edges and
    /// package root. What is **not** recomputed:
    ///
    /// - import resolution: the last known `(importer, import path) -> target`
    ///   map from the build is reused; an import path never seen before stays
    ///   unresolved until the next full build;
    /// - the module graph: there is no reload, so moved or newly created
    ///   modules are not discovered here;
    /// - other files: their entries (and symbols) are untouched; only the list
    ///   of reverse dependencies is returned;
    /// - discovery filters: excludes and `max_files` are not applied, so a file
    ///   handed to `update_file` is indexed even if a fresh scan would skip it.
    pub fn update_file(&mut self, path: &Path) -> Vec<PathBuf> {
        let key = canonical_key(path);
        let source = match fs::read_to_string(&key) {
            Ok(source) => source,
            Err(_) => return Vec::new(),
        };
        let hash = content_hash(source.as_bytes());
        if self
            .files
            .get(&key)
            .is_some_and(|entry| entry.content_hash == hash)
        {
            return Vec::new();
        }
        let program = parse_source(&source);
        let symbols = extract_symbols(&key, &source, &program);
        let mut imports = Vec::new();
        for import in &program.imports {
            let resolution_key = (key.clone(), import.path.clone());
            let resolved = match self.resolutions.get(&resolution_key) {
                Some(resolved) => resolved.clone(),
                None => {
                    self.resolutions.insert(resolution_key, None);
                    None
                }
            };
            imports.push(ImportEdge {
                path: import.path.clone(),
                alias: import.alias.clone(),
                resolved,
            });
        }
        let entry = FileEntry {
            path: key.clone(),
            content_hash: hash,
            package_root: package_root_for(&key),
            symbols,
            imports,
        };
        self.files.insert(key.clone(), entry);
        self.reverse_dependents(&key)
    }

    /// The changed file, then its importers transitively, breadth-first.
    fn reverse_dependents(&self, changed: &Path) -> Vec<PathBuf> {
        let mut result = vec![changed.to_path_buf()];
        let mut seen: BTreeSet<PathBuf> = result.iter().cloned().collect();
        let mut frontier: Vec<PathBuf> = vec![changed.to_path_buf()];
        while !frontier.is_empty() {
            let mut next = BTreeSet::new();
            for dependency in &frontier {
                for entry in self.files.values() {
                    if seen.contains(&entry.path) {
                        continue;
                    }
                    if entry
                        .imports
                        .iter()
                        .any(|edge| edge.resolved.as_deref() == Some(dependency.as_path()))
                    {
                        next.insert(entry.path.clone());
                    }
                }
            }
            for path in &next {
                seen.insert(path.clone());
                result.push(path.clone());
            }
            frontier = next.into_iter().collect();
        }
        result
    }
}

/// Lex and parse one file. Diagnostics are intentionally discarded: the index
/// is best-effort over the parser's partial tree, and reporting syntax errors
/// belongs to the diagnostics pass.
fn parse_source(source: &str) -> Program {
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    parser::parse(&tokens, &mut sink)
}

/// FNV-1a 64-bit hash of the source bytes.
fn content_hash(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Nearest ancestor directory containing `nestpkg.nvpm`.
fn package_root_for(path: &Path) -> Option<PathBuf> {
    let mut current = path.parent();
    while let Some(dir) = current {
        if dir.join("nestpkg.nvpm").is_file() {
            return Some(dir.to_path_buf());
        }
        current = dir.parent();
    }
    None
}

/// Canonical form used as the index key, falling back to the path as given.
fn canonical_key(path: &Path) -> PathBuf {
    match fs::canonicalize(path) {
        Ok(path) => path,
        Err(_) => path.to_path_buf(),
    }
}
