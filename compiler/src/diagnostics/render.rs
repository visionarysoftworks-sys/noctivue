//! Human-readable "inspection docket" rendering for structured diagnostics.
//!
//! This is a *view* over [`Diagnostic`], not a second source of truth: the
//! JSON and LSP renderers remain authoritative (AI_TOOLING.md §2-4). It lives
//! in the compiler crate so that both the CLI and the interpreter's worker
//! threads can use the same vocabulary.

use std::io::IsTerminal;
use std::sync::OnceLock;

use super::{Diagnostic, DiagnosticSink, LabelKind, Severity};

/// One source file's slice of the joined source.
#[derive(Debug, Clone)]
pub struct FileView {
    pub path: String,
    pub base: usize,
    pub source: String,
}

/// Source text plus per-file byte bases, built from `ModuleGraph::joined_source`.
#[derive(Debug, Clone, Default)]
pub struct SourceView {
    pub files: Vec<FileView>,
}

impl SourceView {
    pub fn new(files: &[(String, usize)], joined: &str) -> Self {
        let mut views = Vec::with_capacity(files.len());
        for (i, (path, base)) in files.iter().enumerate() {
            let end = files
                .get(i + 1)
                .map(|(_, b)| *b)
                .unwrap_or_else(|| joined.len());
            let mut start = (*base).min(joined.len());
            let mut stop = end.min(joined.len());
            while start > 0 && !joined.is_char_boundary(start) {
                start -= 1;
            }
            while stop > start && !joined.is_char_boundary(stop) {
                stop -= 1;
            }
            views.push(FileView {
                path: path.clone(),
                base: *base,
                source: joined[start..stop].to_string(),
            });
        }
        Self { files: views }
    }

    pub fn empty() -> Self {
        Self::default()
    }

    /// Resolve a whole-unit byte offset to a file and a local byte offset.
    fn locate(&self, offset: usize) -> Option<(&FileView, usize)> {
        let mut owner = None;
        for file in &self.files {
            if file.base <= offset {
                owner = Some(file);
            } else {
                break;
            }
        }
        owner.map(|f| (f, offset.saturating_sub(f.base)))
    }
}

/// Box characters. ASCII exists for CI logs and terminals without UTF-8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxStyle {
    Unicode,
    Ascii,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderOptions {
    pub color: bool,
    pub box_style: BoxStyle,
}

static CLI_BOX_STYLE: OnceLock<BoxStyle> = OnceLock::new();

/// Set by the CLI's global `--diagnostics-format=<unicode|ascii>` flag.
pub fn set_cli_box_style(style: BoxStyle) {
    let _ = CLI_BOX_STYLE.set(style);
}

impl RenderOptions {
    /// Colour only on an interactive terminal, unless explicitly forced or
    /// disabled by the standard environment variables.
    pub fn current() -> Self {
        let color = if std::env::var_os("CLICOLOR_FORCE").is_some() {
            true
        } else if std::env::var_os("NO_COLOR").is_some() {
            false
        } else {
            std::io::stderr().is_terminal()
        };
        let box_style = CLI_BOX_STYLE
            .get()
            .copied()
            .or_else(|| match std::env::var("NOCT_DIAGNOSTICS").as_deref() {
                Ok("ascii") => Some(BoxStyle::Ascii),
                Ok("unicode") => Some(BoxStyle::Unicode),
                _ => None,
            })
            .unwrap_or(BoxStyle::Unicode);
        Self { color, box_style }
    }
}

const INNER: usize = 60;
const LABEL_WIDTH: usize = 9;

fn summary_footer(sink: &DiagnosticSink, opts: &RenderOptions) -> String {
    let mut errors = 0usize;
    let mut warnings = 0usize;
    let mut info = 0usize;

    for diag in sink.diagnostics() {
        match diag.severity {
            Severity::Error => errors += 1,
            Severity::Warning => warnings += 1,
            Severity::Note | Severity::Help => info += 1,
        }
    }

    let total = errors + warnings + info;
    let total_label = if total == 1 { "fault" } else { "faults" };
    let error_label = if errors == 1 { "error" } else { "errors" };
    let warning_label = if warnings == 1 { "warning" } else { "warnings" };

    let headline = paint(&format!("SUMMARY  {total} {total_label}"), "36", opts);
    let errors_part = if errors > 0 {
        paint(&format!("{errors} {error_label}"), "31", opts)
    } else {
        format!("{errors} {error_label}")
    };
    let warnings_part = if warnings > 0 {
        paint(&format!("{warnings} {warning_label}"), "33", opts)
    } else {
        format!("{warnings} {warning_label}")
    };
    let info_part = if info > 0 {
        paint(&format!("{info} info"), "36", opts)
    } else {
        format!("{info} info")
    };

    format!("{headline} · {errors_part}, {warnings_part}, {info_part}")
}

/// Render every diagnostic in a sink, separated by a blank line.
pub fn render_multi(sink: &DiagnosticSink, source: &SourceView, opts: &RenderOptions) -> String {
    let diags = sink.diagnostics();
    if diags.is_empty() {
        return String::new();
    }

    let mut rendered = diags
        .iter()
        .map(|d| render_docket(d, source, opts))
        .collect::<Vec<_>>()
        .join("\n");

    rendered.push_str("\n\n");
    rendered.push_str(&summary_footer(sink, opts));
    rendered
}

/// Render a single diagnostic as an inspection docket (no trailing newline).
pub fn render_docket(diag: &Diagnostic, source: &SourceView, opts: &RenderOptions) -> String {
    let code = diag.code.as_deref().unwrap_or("NO CODE");
    let mut rows: Vec<Row> = Vec::new();

    rows.push(Row::new("ITEM", item_text(diag, source)));
    rows.push(Row::new("FAULT", truncate_sentence(&diag.message)));

    let (expected, found) = match (&diag.expected, &diag.found) {
        (Some(e), Some(f)) => (Some(e.clone()), Some(f.clone())),
        _ => backtick_pair(&diag.message),
    };
    if let (Some(e), Some(f)) = (expected, found) {
        rows.push(Row::new(
            "DEBIT",
            format!("{e}            CREDIT    {f}"),
        ));
    }

    for label in &diag.labels {
        let label_name = match label.kind {
            LabelKind::Primary => "EVIDENCE",
            LabelKind::Secondary => "SECONDARY",
        };
        if let Some(evidence) = evidence_lines(label.span.start, label.span.end, &label.message, source) {
            for (i, line) in evidence.into_iter().enumerate() {
                rows.push(Row::new(if i == 0 { label_name } else { "" }, line));
            }
        }
    }

    if let Some(fix) = &diag.suggested_fix {
        rows.push(Row::new("REMEDY", fix.message.clone()));
        rows.push(Row::new("", format!("+ {}", fix.replacement)));
    }

    for note in &diag.notes {
        let (label, text) = split_note(note);
        rows.push(Row::new(label, text.to_string()));
    }

    rows.push(Row::stamp(
        status_text(&diag.severity).to_string(),
        diag.severity.clone(),
    ));

    let mut out = Vec::new();
    out.push(header_line(code, opts));
    for row in &rows {
        emit_row(&mut out, row, opts);
    }
    out.push(footer_line(opts));
    out.join("\n")
}

struct Row {
    label: String,
    value: String,
    stamp: Option<Severity>,
}

impl Row {
    fn new(label: &str, value: String) -> Self {
        Self {
            label: label.to_string(),
            value,
            stamp: None,
        }
    }

    fn stamp(value: String, severity: Severity) -> Self {
        Self {
            label: "STATUS".to_string(),
            value,
            stamp: Some(severity),
        }
    }
}

fn header_line(code: &str, opts: &RenderOptions) -> String {
    let title = format!(" NOCTIVUE INSPECTION DOCKET {code} ");
    let (left, right, arm, fill) = match opts.box_style {
        BoxStyle::Unicode => ('┌', '┐', '─', '─'),
        BoxStyle::Ascii => ('+', '+', '-', '-'),
    };
    let content = pad(&title, INNER, fill);
    let plain = format!("{left}{arm}{content}{arm}{right}");
    if opts.color {
        // Colour only the title, not the frame. Work in chars so the
        // Unicode corner characters are never sliced in half.
        let prefix: String = plain.chars().take(2).collect();
        let rest: String = plain.chars().skip(2).collect();
        let title_len = title.chars().count();
        let colored: String = rest.chars().take(title_len).collect();
        let tail: String = rest.chars().skip(title_len).collect();
        format!("{prefix}{}{tail}", paint(&colored, "36", opts))
    } else {
        plain
    }
}

fn footer_line(opts: &RenderOptions) -> String {
    let dash = match opts.box_style {
        BoxStyle::Unicode => '─',
        BoxStyle::Ascii => '-',
    };
    let (left, right) = match opts.box_style {
        BoxStyle::Unicode => ('└', '┘'),
        BoxStyle::Ascii => ('+', '+'),
    };
    format!("{left}{}{right}", dash.to_string().repeat(INNER + 2))
}

fn emit_row(out: &mut Vec<String>, row: &Row, opts: &RenderOptions) {
    let vertical = match opts.box_style {
        BoxStyle::Unicode => '│',
        BoxStyle::Ascii => '|',
    };
    let prefix = if row.label.is_empty() {
        " ".repeat(LABEL_WIDTH + 1)
    } else {
        format!("{:<width$} ", row.label, width = LABEL_WIDTH)
    };
    let avail = INNER.saturating_sub(prefix.chars().count()).max(1);
    let wrapped = wrap(&row.value, avail);
    for (i, line) in wrapped.iter().enumerate() {
        let lead = if i == 0 {
            prefix.clone()
        } else {
            " ".repeat(prefix.chars().count())
        };
        let content = pad(&format!("{lead}{line}"), INNER, ' ');
        out.push(if let Some(severity) = &row.stamp {
            paint(
                &format!("{vertical} {content} {vertical}"),
                stamp_color(severity),
                opts,
            )
        } else if row.label.is_empty() {
            format!("{vertical} {content} {vertical}")
        } else {
            // Colour the label column only. The prefix is ASCII, so byte
            // slicing `content` at its length is safe.
            let cut = prefix.chars().count();
            format!(
                "{vertical} {}{} {vertical}",
                paint(&lead, "36", opts),
                &content[cut..]
            )
        });
    }
}

fn item_text(diag: &Diagnostic, source: &SourceView) -> String {
    let Some(label) = diag.labels.first() else {
        return "<no source location>".to_string();
    };
    let Some((file, local)) = source.locate(label.span.start) else {
        return "<unknown file>".to_string();
    };
    let (line, col) = line_col(&file.source, local);
    fit_tail(&format!("{}:{}:{}", file.path, line, col), INNER - LABEL_WIDTH - 1)
}

/// Keep the useful tail (file name + line:col) when a Windows path is too
/// long for the ticket's fixed width.
fn fit_tail(text: &str, width: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= width {
        return text.to_string();
    }
    let keep = width.saturating_sub(1);
    let tail: String = chars[chars.len().saturating_sub(keep)..].iter().collect();
    format!("…{tail}")
}

fn evidence_lines(
    start: usize,
    end: usize,
    message: &str,
    source: &SourceView,
) -> Option<Vec<String>> {
    let (file, local_start) = source.locate(start)?;
    let text = floor_boundary(&file.source, local_start);
    let line_start = file.source[..text]
        .rfind('\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    let line_end = file.source[text..]
        .find('\n')
        .map(|i| text + i)
        .unwrap_or(file.source.len());
    let source_line = file.source[line_start..line_end]
        .replace('\r', "")
        .replace('\t', "    ");
    let col = file.source[line_start..text].chars().count();
    let width = single_line_span(&file.source, text, end.saturating_sub(start), line_end);
    let carets = "^".repeat(width.max(1));
    let note = if message.is_empty() {
        String::new()
    } else {
        format!("  {message}")
    };
    Some(vec![
        source_line,
        format!("{}{}{}", " ".repeat(col), carets, note),
    ])
}

fn single_line_span(source: &str, start: usize, len: usize, line_end: usize) -> usize {
    let mut end = floor_boundary(source, start.saturating_add(len)).min(line_end);
    while end > start && !source.is_char_boundary(end) {
        end -= 1;
    }
    source[start..end].chars().count()
}

fn line_col(source: &str, offset: usize) -> (usize, usize) {
    let pos = floor_boundary(source, offset);
    let before = &source[..pos];
    let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
    let col = match before.rfind('\n') {
        Some(i) => before[i + 1..].chars().count() + 1,
        None => before.chars().count() + 1,
    };
    (line, col)
}

fn floor_boundary(source: &str, offset: usize) -> usize {
    let mut pos = offset.min(source.len());
    while pos > 0 && !source.is_char_boundary(pos) {
        pos -= 1;
    }
    pos
}

fn status_text(severity: &Severity) -> &'static str {
    match severity {
        Severity::Error => "[ REWORK REQUIRED ]",
        Severity::Warning => "[ REVIEW ADVISED ]",
        Severity::Note => "[ FILED ]",
        Severity::Help => "[ ADVISED ]",
    }
}

fn stamp_color(severity: &Severity) -> &'static str {
    match severity {
        Severity::Error => "31",
        Severity::Warning => "33",
        Severity::Note => "36",
        Severity::Help => "36",
    }
}

fn truncate_sentence(message: &str) -> String {
    match message.find(". ") {
        Some(i) if i + 2 < message.len() => message[..i + 1].to_string(),
        _ => message.to_string(),
    }
}

fn split_note(note: &str) -> (&'static str, &str) {
    let trimmed = note.trim_start();
    if let Some(rest) = trimmed.strip_prefix("= help:") {
        ("REMEDY", rest.trim())
    } else if let Some(rest) = trimmed.strip_prefix("= note:") {
        ("NOTE", rest.trim())
    } else {
        ("NOTE", trimmed)
    }
}

/// Extract a backtick-quoted `expected` / `found` pair from prose. This is a
/// transition shim: producers now set the structured fields, but older
/// diagnostics still only carry the pair in their message.
fn backtick_pair(message: &str) -> (Option<String>, Option<String>) {
    let Some(expected_at) = message.find("expected") else {
        return (None, None);
    };
    let Some(found_at) = message.find("found") else {
        return (None, None);
    };
    if expected_at >= found_at {
        return (None, None);
    }
    let parts: Vec<&str> = message
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() >= 2 {
        (
            Some(parts[0].to_string()),
            Some(parts[1].to_string()),
        )
    } else {
        (None, None)
    }
}

fn pad(text: &str, width: usize, fill: char) -> String {
    let len = text.chars().count();
    if len >= width {
        text.to_string()
    } else {
        format!("{}{}", text, fill.to_string().repeat(width - len))
    }
}

fn wrap(text: &str, width: usize) -> Vec<String> {
    if text.chars().count() <= width {
        return vec![text.to_string()];
    }
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let needed = if current.is_empty() {
            word.chars().count()
        } else {
            current.chars().count() + 1 + word.chars().count()
        };
        if needed > width && !current.is_empty() {
            lines.push(current);
            current = word.to_string();
        } else {
            if !current.is_empty() {
                current.push(' ');
            }
            current.push_str(word);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

fn paint(text: &str, code: &str, opts: &RenderOptions) -> String {
    if opts.color {
        format!("\x1b[{}m{}\x1b[0m", code, text)
    } else {
        text.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::Span;

    fn plain() -> RenderOptions {
        RenderOptions {
            color: false,
            box_style: BoxStyle::Unicode,
        }
    }

    #[test]
    fn docket_contains_stable_code_and_status() {
        let diag = Diagnostic::error("type mismatch in assignment: expected `Int`, found `String`")
            .with_code("E0200")
            .with_span(Span { start: 0, end: 5 }, "here")
            .with_types("Int", "String");
        let out = render_docket(&diag, &SourceView::empty(), &plain());
        assert!(out.contains("E0200"));
        assert!(out.contains("[ REWORK REQUIRED ]"));
        assert!(out.contains("DEBIT"));
        assert!(out.contains("CREDIT    String"));
        assert!(out.starts_with('┌'));
        assert!(out.ends_with('┘'));
    }

    #[test]
    fn ascii_mode_uses_ascii_frame() {
        let opts = RenderOptions {
            color: false,
            box_style: BoxStyle::Ascii,
        };
        let out = render_docket(&Diagnostic::error("boom").with_code("E1000"), &SourceView::empty(), &opts);
        assert!(out.starts_with('+'));
        assert!(!out.contains('┌'));
    }

    #[test]
    fn line_and_column_are_one_based() {
        let source = SourceView::new(
            &[("main.nv".to_string(), 0)],
            "let a = 1\nlet x: Int = \"hi\";\n",
        );
        let diag = Diagnostic::error("mismatch")
            .with_span(Span { start: 23, end: 26 }, "here");
        let out = render_docket(&diag, &source, &plain());
        assert!(out.contains("main.nv:2:14"), "got:\n{out}");
        assert!(out.contains("let x: Int = \"hi\";"));
        assert!(out.contains("^^^"), "got:\n{out}");
    }

    #[test]
    fn runtime_diagnostic_without_span_has_placeholder_item() {
        let out = render_docket(
            &Diagnostic::error("runtime error: no `main` function found").with_code("E1000"),
            &SourceView::empty(),
            &plain(),
        );
        assert!(out.contains("<no source location>"));
        assert!(!out.contains("EVIDENCE"));
    }
}
