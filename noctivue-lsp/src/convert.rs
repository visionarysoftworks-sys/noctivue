//! Compiler-native values ↔ Language Server Protocol types.
//!
//! The compiler frontend deliberately knows nothing about `lsp_types`
//! (TOOLCHAIN_REBUILD_PLAN.md Phase 1): it speaks byte-offset [`Span`]s,
//! line/character positions in UTF-16 code units ([`LinePosition`]), and its
//! own small result structs ([`compiler::analysis::Hover`],
//! [`compiler::analysis::CompletionItem`], …). This module is the single
//! place where those become protocol values.

use std::path::{Path, PathBuf};

use compiler::analysis::{
    self, CompletionItem as AnalysisCompletionItem, CompletionKind, Hover as AnalysisHover,
    LinePosition,
};
use compiler::diagnostics::{Diagnostic as CompilerDiagnostic, Severity, Span};
use lsp_types::{
    CompletionItem, CompletionItemKind, Diagnostic, DiagnosticRelatedInformation,
    DiagnosticSeverity, Hover, HoverContents, Location, MarkupContent, MarkupKind, NumberOrString,
    Position, Range, Uri,
};

/// LSP position → the compiler's protocol-neutral position (UTF-16 columns).
pub fn line_position(position: Position) -> LinePosition {
    LinePosition::new(position.line as usize, position.character as usize)
}

/// Identifier under an LSP position (`None` on whitespace/unknown).
pub fn identifier_at(source: &str, position: Position) -> Option<String> {
    analysis::identifier_at(source, line_position(position))
}

fn position_at(source: &str, offset: usize) -> Position {
    let pos = analysis::byte_offset_to_position(source, offset);
    Position::new(pos.line as u32, pos.character as u32)
}

/// Byte-offset [`Span`] → LSP [`Position`] (0-based line/UTF-16 character).
pub fn span_to_position(source: &str, span: &Span) -> Position {
    position_at(source, span.start)
}

/// Byte-offset [`Span`] → LSP [`Range`].
pub fn span_to_range(source: &str, span: &Span) -> Range {
    Range::new(
        span_to_position(source, span),
        position_at(source, span.end),
    )
}

/// Convert a compiler [`CompilerDiagnostic`] to an LSP [`Diagnostic`] for `uri`.
///
/// Secondary labels become `relatedInformation` pointing at the same
/// document (compiler labels are same-file — never `file://dummy`).
pub fn diagnostic_to_lsp(source: &str, uri: &Uri, diag: &CompilerDiagnostic) -> Diagnostic {
    let severity = match diag.severity {
        Severity::Error => DiagnosticSeverity::ERROR,
        Severity::Warning => DiagnosticSeverity::WARNING,
        Severity::Note => DiagnosticSeverity::INFORMATION,
        Severity::Help => DiagnosticSeverity::HINT,
    };

    let range = if let Some(label) = diag.labels.first() {
        span_to_range(source, &label.span)
    } else {
        // Fallback: entire file
        Range::new(Position::new(0, 0), Position::new(0, 0))
    };

    let code = diag.code.clone().map(NumberOrString::String);

    // Related information (additional labels beyond the first)
    let related: Option<Vec<DiagnosticRelatedInformation>> = if diag.labels.len() > 1 {
        Some(
            diag.labels
                .iter()
                .skip(1)
                .map(|label| DiagnosticRelatedInformation {
                    location: Location {
                        uri: uri.clone(),
                        range: span_to_range(source, &label.span),
                    },
                    message: label.message.clone(),
                })
                .collect(),
        )
    } else {
        None
    };

    let tags = None; // Could add Deprecated/Unnecessary tags if needed

    Diagnostic::new(
        range,
        Some(severity),
        code,
        Some("noctivue".to_string()),
        diag.message.clone(),
        related,
        tags,
    )
}

/// Map an LSP URI (or plain path) to a filesystem path.
/// Handles `file://` prefixes and `%XX` escapes; returns `None`
/// when the input cannot name a file.
pub fn uri_to_fs_path(uri: &str) -> Option<PathBuf> {
    let s = uri.strip_prefix("file://").unwrap_or(uri);
    let mut bytes: Vec<u8> = Vec::with_capacity(s.len());
    let mut it = s.as_bytes().iter();
    while let Some(&b) = it.next() {
        if b == b'%' {
            let hi = *it.next()?;
            let lo = *it.next()?;
            let hex = |c: u8| (c as char).to_digit(16);
            bytes.push(((hex(hi)? << 4) | hex(lo)?) as u8);
        } else {
            bytes.push(b);
        }
    }
    let decoded = String::from_utf8(bytes).ok()?;
    // Windows `file:///C:/...` carries one leading slash too many;
    // Unix `/home/...` must keep its own.
    let trimmed = decoded.strip_prefix('/').unwrap_or(&decoded);
    let path = if trimmed.len() >= 2
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && &trimmed[1..2] == ":"
    {
        PathBuf::from(trimmed)
    } else {
        PathBuf::from(&decoded)
    };
    Some(path)
}

/// Filesystem path → `file://` URI (forward slashes; `C:\` → `file:///C:/`).
///
/// Windows verbatim prefixes (`\\?\C:\...`, `\\?\UNC\server\share\...`)
/// are stripped first: `fs::canonicalize` produces them, and keeping the
/// prefix would yield `file:////?/...`, an empty-authority URI whose path
/// starts with `//`, which strict URI parsers reject.
pub fn fs_path_to_uri(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let s = if let Some(rest) = raw.strip_prefix("//?/") {
        if rest.len() >= 4 && rest.as_bytes()[..4].eq_ignore_ascii_case(b"UNC/") {
            format!("//{}", &rest[4..])
        } else {
            rest.to_string()
        }
    } else {
        raw
    };
    // UNC paths put the server in the URI authority (`file://server/share`);
    // drive and Unix paths keep a single-rooted path component (`file:///...`).
    if let Some(unc) = s.strip_prefix("//") {
        format!("file://{unc}")
    } else if s.len() >= 2 && s.as_bytes()[1] == b':' {
        format!("file:///{s}")
    } else if s.starts_with('/') {
        format!("file://{s}")
    } else {
        format!("file:///{s}")
    }
}

/// Compiler hover card → LSP [`Hover`] (markdown contents, span range).
pub fn hover_to_lsp(source: &str, hover: AnalysisHover) -> Hover {
    Hover {
        contents: HoverContents::Markup(MarkupContent {
            kind: MarkupKind::Markdown,
            value: hover.contents,
        }),
        range: hover.range.map(|span| span_to_range(source, &span)),
    }
}

fn completion_kind(kind: CompletionKind) -> CompletionItemKind {
    match kind {
        CompletionKind::Struct => CompletionItemKind::STRUCT,
        CompletionKind::Function => CompletionItemKind::FUNCTION,
        CompletionKind::Enum => CompletionItemKind::ENUM,
        CompletionKind::Const => CompletionItemKind::CONSTANT,
        CompletionKind::Trait => CompletionItemKind::INTERFACE,
        CompletionKind::Component => CompletionItemKind::CLASS,
        CompletionKind::Module => CompletionItemKind::MODULE,
        CompletionKind::Variable => CompletionItemKind::VARIABLE,
        CompletionKind::Import => CompletionItemKind::MODULE,
        CompletionKind::Field => CompletionItemKind::FIELD,
        CompletionKind::Variant => CompletionItemKind::ENUM_MEMBER,
        CompletionKind::Method => CompletionItemKind::METHOD,
        CompletionKind::Keyword => CompletionItemKind::KEYWORD,
    }
}

/// Compiler completion item → LSP [`CompletionItem`].
pub fn completion_to_lsp(item: AnalysisCompletionItem) -> CompletionItem {
    CompletionItem {
        label: item.label,
        kind: Some(completion_kind(item.kind)),
        detail: item.detail,
        documentation: None,
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostic_related_info_points_at_document_uri() {
        let uri: Uri = "file:///test.nv".parse().unwrap();
        let diag = CompilerDiagnostic::error("two labels")
            .with_span(Span { start: 0, end: 1 }, "first")
            .with_span(Span { start: 2, end: 3 }, "second");
        let lsp = diagnostic_to_lsp("ab\ncd", &uri, &diag);
        let related = lsp.related_information.expect("related info");
        assert_eq!(related.len(), 1);
        assert_eq!(related[0].location.uri.as_str(), "file:///test.nv");
    }

    #[test]
    fn span_ranges_count_utf16_units() {
        // `😀` is 4 bytes but 2 UTF-16 code units.
        let source = "a😀b\nxy";
        let range = span_to_range(source, &Span { start: 1, end: 5 });
        assert_eq!(range.start, Position::new(0, 1));
        assert_eq!(range.end, Position::new(0, 3));
        // Second line: byte 8 is `y` at character 1.
        assert_eq!(
            span_to_position(source, &Span { start: 8, end: 8 }),
            Position::new(1, 1)
        );
    }

    #[test]
    fn file_uri_round_trips() {
        let uri = fs_path_to_uri(Path::new("/test.nv"));
        assert_eq!(uri, "file:///test.nv");
        assert_eq!(uri_to_fs_path(&uri), Some(PathBuf::from("/test.nv")));
    }

    #[test]
    fn file_uri_strips_windows_verbatim_and_formats_unc_paths() {
        // `fs::canonicalize` on Windows returns verbatim paths; keeping the
        // `\\?\` prefix would make an empty-authority URI with a `//` path.
        assert_eq!(
            fs_path_to_uri(Path::new(r"\\?\D:\Projects\Noctivue\lib\main.nv")),
            "file:///D:/Projects/Noctivue/lib/main.nv"
        );
        assert_eq!(
            fs_path_to_uri(Path::new(r"\\?\unc\server\share\lib\main.nv")),
            "file://server/share/lib/main.nv"
        );
        assert_eq!(
            fs_path_to_uri(Path::new(r"\\server\share\lib\main.nv")),
            "file://server/share/lib/main.nv"
        );
        assert_eq!(
            fs_path_to_uri(Path::new(r"C:\Projects\main.nv")),
            "file:///C:/Projects/main.nv"
        );
    }
}
