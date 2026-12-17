//! Structured diagnostics shared by all compiler stages.
//!
//! Every stage MUST emit diagnostics through this module rather than writing to stderr
//! directly, so that `noct diagnostics --json` can surface them machine-readably
//! (AI_TOOLING.md §2, COMPILER_ARCHITECTURE.md §6).

pub mod render;

/// Severity level of a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Note,
    Help,
}

impl Severity {
    /// The stable human-facing word for this severity. Shared by every
    /// renderer so the vocabulary cannot drift between commands.
    pub fn as_str(&self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
            Severity::Help => "help",
        }
    }
}

/// A half-open byte range `[start, end)` within a source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

/// Whether a label is the primary location or a secondary reference.
///
/// `with_span` produces `Primary`; `with_secondary_span` produces `Secondary`.
/// The distinction used to be erased, which made the borrow checker's
/// "moved here / used here after move" pair impossible to render differently.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LabelKind {
    Primary,
    Secondary,
}

/// A single label attached to a span in a diagnostic.
#[derive(Debug, Clone)]
pub struct Label {
    pub span: Span,
    pub message: String,
    pub kind: LabelKind,
}

/// A machine-applicable suggested fix attached to a diagnostic.
///
/// This is a structured edit description (what to put where), not free
/// text: external tooling (editors, AI agents — see AI_TOOLING.md §4)
/// can apply `replacement` at `span` without parsing the human-readable
/// `message`. Added for the borrow checker's use-after-move diagnostics;
/// other passes should reuse it rather than embedding fix instructions
/// in message strings.
#[derive(Debug, Clone)]
pub struct Suggestion {
    /// Human-readable description of the suggested fix.
    pub message: String,
    /// Replacement source text for `span`.
    pub replacement: String,
    /// The span to replace.
    pub span: Span,
}

/// A structured compiler diagnostic.
///
/// Diagnostics are emitted by every stage and collected in a [`DiagnosticSink`].
/// They serialize to JSON for `noct diagnostics --json`.
#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: Severity,
    /// Short, human-readable summary of the problem.
    pub message: String,
    /// Source labels (primary and secondary spans).
    pub labels: Vec<Label>,
    /// Optional longer explanation or suggested fix.
    pub notes: Vec<String>,
    /// Optional machine-applicable suggested fix.
    pub suggested_fix: Option<Suggestion>,
    /// Stable error code, e.g. `"E0001"`.
    pub code: Option<String>,
    /// Structured "should be" side of a mismatch (e.g. `Int`).
    pub expected: Option<String>,
    /// Structured "was found" side of a mismatch (e.g. `String`).
    pub found: Option<String>,
}

impl Diagnostic {
    pub fn error(message: impl Into<String>) -> Self {
        Diagnostic {
            severity: Severity::Error,
            message: message.into(),
            labels: Vec::new(),
            notes: Vec::new(),
            suggested_fix: None,
            code: None,
            expected: None,
            found: None,
        }
    }

    pub fn warning(message: impl Into<String>) -> Self {
        Diagnostic {
            severity: Severity::Warning,
            message: message.into(),
            labels: Vec::new(),
            notes: Vec::new(),
            suggested_fix: None,
            code: None,
            expected: None,
            found: None,
        }
    }

    /// An informational diagnostic (maps to LSP `INFORMATION`).
    pub fn note(message: impl Into<String>) -> Self {
        Diagnostic {
            severity: Severity::Note,
            ..Diagnostic::error(message)
        }
    }

    /// A suggestion diagnostic (maps to LSP `HINT`).
    pub fn help(message: impl Into<String>) -> Self {
        Diagnostic {
            severity: Severity::Help,
            ..Diagnostic::error(message)
        }
    }

    pub fn with_span(mut self, span: Span, label: impl Into<String>) -> Self {
        self.labels.push(Label {
            span,
            message: label.into(),
            kind: LabelKind::Primary,
        });
        self
    }

    /// Attach a secondary span label (e.g. "value moved here" alongside
    /// the primary "value used here"). Serialized as an additional entry
    /// in the diagnostic's `labels` array, with `kind: "secondary"`.
    pub fn with_secondary_span(mut self, span: Span, label: impl Into<String>) -> Self {
        self.labels.push(Label {
            span,
            message: label.into(),
            kind: LabelKind::Secondary,
        });
        self
    }

    /// Record both sides of a mismatch without parsing them back out of
    /// the human-readable message.
    pub fn with_types(mut self, expected: impl Into<String>, found: impl Into<String>) -> Self {
        self.expected = Some(expected.into());
        self.found = Some(found.into());
        self
    }

    /// Attach a machine-applicable suggested fix.
    pub fn with_suggestion(mut self, suggestion: Suggestion) -> Self {
        self.suggested_fix = Some(suggestion);
        self
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    pub fn with_code(mut self, code: impl Into<String>) -> Self {
        self.code = Some(code.into());
        self
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

/// Collects diagnostics from all pipeline stages.
#[derive(Debug, Default)]
pub struct DiagnosticSink {
    diagnostics: Vec<Diagnostic>,
}

impl DiagnosticSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn emit(&mut self, diag: Diagnostic) {
        if let Some(existing) = self.diagnostics.iter_mut().find(|existing| {
            existing.severity == diag.severity
                && existing.message == diag.message
                && existing.code == diag.code
                && existing.expected == diag.expected
                && existing.found == diag.found
                && existing.labels.len() == diag.labels.len()
                && existing.labels.iter().zip(&diag.labels).all(|(left, right)| {
                    left.span == right.span
                        && left.message == right.message
                        && left.kind == right.kind
                })
        }) {
            if existing.suggested_fix.is_none() {
                existing.suggested_fix = diag.suggested_fix;
            }
            for note in diag.notes {
                if !existing.notes.contains(&note) {
                    existing.notes.push(note);
                }
            }
            return;
        }
        self.diagnostics.push(diag);
    }

    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|d| d.is_error())
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn take(self) -> Vec<Diagnostic> {
        self.diagnostics
    }
}

#[cfg(test)]
mod tests {
    use super::{Diagnostic, DiagnosticSink, Span, Suggestion};

    #[test]
    fn identical_diagnostics_merge_without_losing_suggested_fixes() {
        let mut sink = DiagnosticSink::new();
        let span = Span { start: 4, end: 4 };
        sink.emit(
            Diagnostic::error("expected a type")
                .with_span(span.clone(), "here")
                .with_code("E0107"),
        );
        sink.emit(
            Diagnostic::error("expected a type")
                .with_span(span.clone(), "here")
                .with_code("E0107")
                .with_suggestion(Suggestion {
                    message: "Add an explicit type.".to_string(),
                    replacement: "Int".to_string(),
                    span,
                }),
        );

        assert_eq!(sink.diagnostics().len(), 1);
        assert!(
            sink.diagnostics()[0].suggested_fix.is_some(),
            "duplicate diagnostics should preserve the available fix"
        );
    }
}
