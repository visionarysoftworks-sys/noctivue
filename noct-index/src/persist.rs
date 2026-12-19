//! On-disk snapshot of the index.
//!
//! The persisted format is a versioned envelope over dedicated snapshot
//! types, not the in-memory [`Index`](crate::Index) itself:
//!
//! ```json
//! { "schema": 1, "options_fingerprint": "…", "files": [ … ] }
//! ```
//!
//! The `(importer, import path) -> target` resolution map is deliberately
//! not stored: it is derived from each file's import edges on load, so a
//! snapshot can never disagree with the edges it contains. Unknown schemas
//! are treated as a cache miss by [`Index::load_from`](crate::Index::load_from).

use std::path::PathBuf;

use compiler::diagnostics::Span;
use serde::{Deserialize, Serialize};

use crate::index::{content_hash, FileEntry, ImportEdge, IndexOptions};
use crate::symbol::{Symbol, SymbolKind};

/// Envelope schema. Bump whenever a snapshot field changes meaning; a
/// snapshot with any other value is an unusable cache, never an error.
pub(crate) const SCHEMA_VERSION: u32 = 1;

/// The persisted document.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    pub schema: u32,
    /// Fingerprint of the [`IndexOptions`] the snapshot was built with.
    /// Advisory: `reconcile` re-discovers from its own options anyway, but a
    /// caller can compare fingerprints to skip even that scan.
    pub options_fingerprint: String,
    pub files: Vec<FileSnapshot>,
}

/// One file entry in a snapshot.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct FileSnapshot {
    pub path: PathBuf,
    pub content_hash: u64,
    #[serde(default)]
    pub package_root: Option<PathBuf>,
    #[serde(default)]
    pub symbols: Vec<SymbolSnapshot>,
    #[serde(default)]
    pub imports: Vec<ImportSnapshot>,
}

/// One symbol in a snapshot.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct SymbolSnapshot {
    pub name: String,
    pub kind: SymbolKind,
    pub path: PathBuf,
    pub span: SpanSnapshot,
    #[serde(default)]
    pub container: Option<String>,
    pub signature: String,
    pub exported: bool,
    #[serde(default)]
    pub doc: Option<String>,
}

/// One import edge in a snapshot.
#[derive(Debug, Serialize, Deserialize)]
pub(crate) struct ImportSnapshot {
    pub path: Vec<String>,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(default)]
    pub resolved: Option<PathBuf>,
}

/// A half-open byte range. The compiler's [`Span`] stays serde-free.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(crate) struct SpanSnapshot {
    pub start: usize,
    pub end: usize,
}

impl SpanSnapshot {
    fn from_span(span: &Span) -> Self {
        SpanSnapshot {
            start: span.start,
            end: span.end,
        }
    }

    fn to_span(self) -> Span {
        Span {
            start: self.start,
            end: self.end,
        }
    }
}

impl FileSnapshot {
    pub(crate) fn from_entry(entry: &FileEntry) -> Self {
        FileSnapshot {
            path: entry.path.clone(),
            content_hash: entry.content_hash,
            package_root: entry.package_root.clone(),
            symbols: entry
                .symbols
                .iter()
                .map(SymbolSnapshot::from_symbol)
                .collect(),
            imports: entry
                .imports
                .iter()
                .map(ImportSnapshot::from_edge)
                .collect(),
        }
    }

    pub(crate) fn to_entry(&self) -> FileEntry {
        FileEntry {
            path: self.path.clone(),
            content_hash: self.content_hash,
            package_root: self.package_root.clone(),
            symbols: self.symbols.iter().map(SymbolSnapshot::to_symbol).collect(),
            imports: self.imports.iter().map(ImportSnapshot::to_edge).collect(),
        }
    }
}

impl SymbolSnapshot {
    fn from_symbol(symbol: &Symbol) -> Self {
        SymbolSnapshot {
            name: symbol.name.clone(),
            kind: symbol.kind,
            path: symbol.path.clone(),
            span: SpanSnapshot::from_span(&symbol.span),
            container: symbol.container.clone(),
            signature: symbol.signature.clone(),
            exported: symbol.exported,
            doc: symbol.doc.clone(),
        }
    }

    fn to_symbol(&self) -> Symbol {
        Symbol {
            name: self.name.clone(),
            kind: self.kind,
            path: self.path.clone(),
            span: self.span.to_span(),
            container: self.container.clone(),
            signature: self.signature.clone(),
            exported: self.exported,
            doc: self.doc.clone(),
        }
    }
}

impl ImportSnapshot {
    fn from_edge(edge: &ImportEdge) -> Self {
        ImportSnapshot {
            path: edge.path.clone(),
            alias: edge.alias.clone(),
            resolved: edge.resolved.clone(),
        }
    }

    fn to_edge(&self) -> ImportEdge {
        ImportEdge {
            path: self.path.clone(),
            alias: self.alias.clone(),
            resolved: self.resolved.clone(),
        }
    }
}

/// Deterministic fingerprint of the options that shape an index: roots,
/// package roots, excludes and the file cap. Paths use their lossy string
/// form so the fingerprint is stable across runs on the same machine.
pub(crate) fn options_fingerprint(options: &IndexOptions) -> String {
    let mut parts: Vec<String> = Vec::new();
    for root in &options.roots {
        parts.push(format!("root:{}", root.to_string_lossy()));
    }
    for root in &options.package_roots {
        parts.push(format!("package:{}", root.to_string_lossy()));
    }
    for exclude in &options.excludes {
        parts.push(format!("exclude:{exclude}"));
    }
    parts.push(format!("max-files:{}", options.max_files));
    format!("{:016x}", content_hash(parts.join("\n").as_bytes()))
}
