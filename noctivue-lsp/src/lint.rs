//! `noct-lint` integration: run the linter and map its warnings to LSP.
//!
//! Boundary: the rules live in `noct-lint`; this module only chooses the
//! options, converts warnings to protocol values and exposes the ranges code
//! actions need. Lint runs on the same text the analyzer sees, so its byte
//! spans always index a valid document.
//!
//! Editor defaults: every default-on rule, no style rules
//! (`include_style: false` - DECISIONS.md Issue 7 keeps those opt-in), and the
//! same package roots the analyzer uses for import resolution, so lint and
//! the compiler agree about what an import refers to.

use lsp_types::{Diagnostic, DiagnosticSeverity, NumberOrString, Position, Range, Uri};

use crate::text::LineIndex;
use crate::workspace;

/// Lint `text` for `uri` with the editor defaults (see the module docs).
pub(crate) fn lint(uri: &Uri, text: &str) -> Vec<noct_lint::Warning> {
    let options = noct_lint::LintOptions {
        include_style: false,
        package_roots: workspace::package_roots_for(uri),
    };
    noct_lint::lint_file(&workspace::analysis_path(uri), text, &options)
}

/// The LSP range of one warning: its autofix span when the rule has a
/// machine-applicable fix, else the whole reported line (the linter reports a
/// 1-based line; positions are 0-based and UTF-16).
pub(crate) fn warning_range(text: &str, warning: &noct_lint::Warning) -> Range {
    let index = LineIndex::new(text);
    if let Some(fix) = &warning.fix {
        return index.byte_range_to_range(text, fix.start, fix.end);
    }
    let line = warning
        .line
        .saturating_sub(1)
        .min(index.line_count().saturating_sub(1));
    Range::new(
        Position::new(line as u32, 0),
        Position::new(line as u32, index.line_utf16_len(text, line)),
    )
}

/// LSP diagnostic for one lint warning. The message is the linter's own, the
/// code is the rule id (so clients can filter or disable per rule) and the
/// source marks the producer.
pub(crate) fn warning_to_diagnostic(text: &str, warning: &noct_lint::Warning) -> Diagnostic {
    Diagnostic::new(
        warning_range(text, warning),
        Some(DiagnosticSeverity::WARNING),
        Some(NumberOrString::String(warning.rule.to_string())),
        Some("noctivue-lint".to_string()),
        warning.message.clone(),
        None,
        None,
    )
}

/// Every lint warning of `text` as LSP diagnostics, in the linter's
/// deterministic (line, rule) order.
pub(crate) fn lint_diagnostics(uri: &Uri, text: &str) -> Vec<Diagnostic> {
    lint(uri, text)
        .iter()
        .map(|warning| warning_to_diagnostic(text, warning))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uri() -> Uri {
        "file:///t.nv".parse().unwrap()
    }

    const MATCH_SRC: &str = concat!(
        "state Color:\n",
        "    Red\n",
        "    Green\n",
        "\n",
        "derive describe(c: Color) -> String:\n",
        "    route c:\n",
        "        Red:\n",
        "            \"red\"\n",
        "        otherwise:\n",
        "            \"other\"\n",
    );

    /// A rule with an autofix points at the fix span; a rule without one
    /// falls back to the whole reported line.
    #[test]
    fn fix_warnings_use_the_fix_span_and_others_the_line_range() {
        let warnings = lint(&uri(), MATCH_SRC);
        let l001 = warnings
            .iter()
            .find(|warning| warning.rule == "L-001")
            .expect("L-001 fires on a bare variant arm");
        assert!(l001.fix.is_some(), "L-001 carries a fix");
        assert_eq!(
            warning_range(MATCH_SRC, l001),
            Range::new(Position::new(6, 8), Position::new(6, 11)),
            "the fix span is the bare `Red` on the route row"
        );
        assert_eq!(l001.fix.as_ref().unwrap().replacement, "Color.Red");

        let import_src = "import unused_mod\n\nshift main():\n    print(\"hi\")\n";
        let warnings = lint(&uri(), import_src);
        let l002 = warnings
            .iter()
            .find(|warning| warning.rule == "L-002")
            .expect("L-002 fires on an unused import");
        assert!(l002.fix.is_none(), "L-002 has no autofix");
        assert_eq!(
            warning_range(import_src, l002),
            Range::new(Position::new(0, 0), Position::new(0, 17)),
            "without a fix the whole line is reported"
        );
    }

    /// The protocol fields an editor groups warnings by: source, rule code
    /// and warning severity.
    #[test]
    fn warnings_become_sourced_warning_diagnostics() {
        let import_src = "import unused_mod\n\nshift main():\n    print(\"hi\")\n";
        let warnings = lint(&uri(), import_src);
        let l002 = warnings
            .iter()
            .find(|warning| warning.rule == "L-002")
            .expect("L-002");
        let diagnostic = warning_to_diagnostic(import_src, l002);
        assert_eq!(diagnostic.source.as_deref(), Some("noctivue-lint"));
        assert_eq!(
            diagnostic.code,
            Some(NumberOrString::String("L-002".to_string()))
        );
        assert_eq!(diagnostic.severity, Some(DiagnosticSeverity::WARNING));
    }
}
