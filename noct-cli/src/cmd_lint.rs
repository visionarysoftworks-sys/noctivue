//! `noct lint` — run the official Noctivue linter.
//!
//! [Phase 4 / M3] Default-on rules enforce things the grammar can't
//! (TOOLCHAIN.md §5). Style-preference rules (e.g. "prefer concise
//! over explicit declaration style") ship **default-off** per
//! DECISIONS.md Issue 7 — none exist yet; when the first lands it
//! must be opt-in, never silently on.
//!
//! Rule L-001 (default-on, P-002): a match arm whose pattern is a
//! bare `Ident(name)` where `name` equals a visible enum variant
//! name (top-level `Item::Enum` variants in the file, plus the
//! prelude constructors `Some`/`Ok`/`Err`/`None`) AND the arm is not
//! the last arm of the match is a binding that matches everything —
//! every arm below it is dead, and the match silently tests nothing.
//! The parser cannot reject it and the type checker treats it as a
//! legal binding, so only a lint can catch it.
//!
//! Deliberately NOT warned: trailing bare-`None` arms (the
//! codebase-wide `Some(v):`/`None:` idiom — positionally correct by
//! accident of order), `_` (parses as `Wildcard`, never `Ident`),
//! and `Variant(…)` arms (already the correct form).
//!
//! Detection for both rules runs pre-typeck on the parsed `Program`
//! (no type info needed, so no false positives on ordinary bindings
//! like `x`). Warnings go to stderr (or stdout as JSON with
//! `--json`); exit code stays 0 on warnings (they are warnings, not
//! errors). `--fix` is honestly unimplemented.
//!
//! Rule L-002 (default-on): a top-level `import`/`use` binding that
//! is never referenced anywhere in the file (expression idents,
//! callee positions, type expressions, struct-literal type names —
//! never patterns, which bind rather than reference, and never bare
//! member-field names). Shadowing errs toward silence (a missed
//! warning, never a false positive).
//!
//! Rule L-003 (default-off, opt-in via `--style` / `--include-style`):
/// a PUBLIC item (an `export`-wrapped function, struct, enum, or
/// trait — the only visibility the AST exposes) missing consecutive
/// `///` doc comments. Exported members (struct fields, enum
/// variants, trait methods) carry no per-member visibility in the
/// AST, so every member of an exported parent is treated as public.
/// Presence uses the shared `analysis::doc_comment_for` rule (one
/// rule, two consumers with hover/`noct doc`). Private (non-exported)
/// items never warn.
///
/// Rule L-004 (default-off, opt-in via `--style` / `--include-style`):
/// prefer whole-module import (`import m`) over 3+ per-item imports
/// (`import m::A`, `import m::B`, `import m::C`) from the same module.
/// This reduces visual noise and makes re-exports (`export import m`)
/// practical. The threshold is 3 because 1-2 explicit imports are
/// idiomatic for single uses; at 3+ a module import is cleaner.
///
/// Rule L-005 (default-off, opt-in via `--style` / `--include-style`):
/// fallible functions should return `Result<T, String>` or `Result<T, ErrorInfo>`
/// — ad-hoc error types (e.g., `Result<T, MyError>`) are flagged. The stdlib
/// convention is `Result<T, String>` for all fallible functions; `ErrorInfo`
/// is the structured alternative. Application error enums are permitted but
/// should be documented. This rule catches unintentional deviations from the
/// `Result<T, String>` convention.
///
/// Usage:
///   noct lint [file.nv ...] [--json] [--fix] [--style|--include-style]
///   noct lint --help
use std::fs;
use std::path::Path;

use compiler::diagnostics::render::{render_docket, RenderOptions, SourceView};
use compiler::diagnostics::{Diagnostic, Span, Suggestion};
use noct_lint::{lint_file, Fix, LintOptions, Warning};

pub fn run(args: &[String]) -> i32 {
    let mut fix_mode = false;
    let mut json_mode = false;
    let mut style_mode = false;
    let mut files: Vec<String> = Vec::new();

    for arg in args {
        match arg.as_str() {
            "--fix" => fix_mode = true,
            "--json" => json_mode = true,
            "--style" | "--include-style" => style_mode = true,
            "--help" | "-h" => {
                println!("noct lint — run the official Noctivue linter");
                println!();
                println!("USAGE:");
                println!("    noct lint [file.nv ...] [--json] [--fix] [--style]");
                println!();
                println!("OPTIONS:");
                println!("    --json  Output warnings as JSON to stdout");
                println!("    --fix   Apply L-001 autofixes (bare-ident → Ident() in match arms)");
                println!("    --style, --include-style");
                println!("            Enable default-off style rules (L-003: public items need `///` docs, L-004: prefer whole-module import, L-005: prefer Result<T, String> over ad-hoc error types)");
                return 0;
            }
            other => {
                if other.starts_with('-') {
                    eprintln!("noct lint: unknown flag `{other}`");
                    return 1;
                }
                files.push(other.to_string());
            }
        }
    }

    if files.is_empty() {
        if std::path::Path::new("nestpkg.nvpm").is_file()
            && std::path::Path::new("lib/main.nv").is_file()
        {
            files.push("lib/main.nv".to_string());
        } else {
            // Preserve the single-directory convenience outside generated projects.
            let entries = match std::fs::read_dir(".") {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("noct lint: cannot read directory: {e}");
                    return 1;
                }
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) == Some("nv") {
                    if let Some(file) = path.to_str() {
                        files.push(file.to_string());
                    }
                }
            }
        }
    }

    // Package roots for import resolution: the content store plus the
    // project's path dependencies - the same roots `noct run` uses.
    let mut package_roots = vec![crate::store::Store::open().resolution_root()];
    match crate::cmd_run::path_dependency_roots() {
        Ok(mut roots) => package_roots.append(&mut roots),
        Err(e) => {
            eprintln!("noct lint: {e}");
            return 1;
        }
    }
    let options = LintOptions {
        include_style: style_mode,
        package_roots,
    };

    // (file, source, warnings) in argument order - JSON mode needs them buffered.
    let mut all: Vec<(String, String, Vec<Warning>)> = Vec::new();
    for file in &files {
        let path = Path::new(file);
        let source = match fs::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("noct lint: {file}: cannot read: {e}");
                return 1;
            }
        };
        let warnings = lint_file(file, &source, &options);
        all.push((file.clone(), source, warnings));
    }
    let warnings: usize = all.iter().map(|(_, _, ws)| ws.len()).sum();

    if json_mode {
        print_json(&all);
    } else {
        // Human output goes through the same inspection docket as compiler
        // diagnostics. The JSON schema and --fix behaviour stay unchanged.
        for (file, source, ws) in &all {
            let view = SourceView::new(&[(file.clone(), 0)], source);
            let options = RenderOptions::current();
            let mut text = String::new();
            for w in ws {
                text.push_str(&render_docket(&to_diagnostic(w, source), &view, &options));
                text.push('\n');
            }
            eprint!("{text}");
        }
    }

    if fix_mode && warnings > 0 {
        let mut fixed = 0usize;
        for (file, source, ws) in &all {
            if let Some(fixed_src) = apply_fixes(source, ws) {
                if let Err(e) = fs::write(file, fixed_src) {
                    eprintln!("noct lint: cannot write fix to {file}: {e}");
                    return 1;
                }
                fixed += 1;
            }
        }
        if fixed > 0 {
            eprintln!("noct lint: fixed {fixed} file(s)");
        } else {
            eprintln!("noct lint: --fix found no autofixable warnings");
        }
        // After fixing, re-lint to report any remaining warnings.
        eprintln!("noct lint: re-run lint to check remaining warnings");
    }
    0
}

/// Apply all L-001 fixes (bare-ident → `Ident()` in match arms) to source.
/// Returns the fixed source if any changes were made, None otherwise.
/// Fixes are applied right-to-left so byte offsets stay valid.
fn apply_fixes(source: &str, warnings: &[Warning]) -> Option<String> {
    let fixes: Vec<&Fix> = warnings.iter().filter_map(|w| w.fix.as_ref()).collect();
    if fixes.is_empty() {
        return None;
    }
    let mut fixed = source.to_string();
    let mut sorted: Vec<&Fix> = fixes;
    sorted.sort_by(|a, b| b.start.cmp(&a.start));
    for fix in sorted {
        fixed.replace_range(fix.start..fix.end, &fix.replacement);
    }
    Some(fixed)
}

/// Machine-readable form: one JSON array to stdout (stderr stays
/// clean for piping). Hand-rolled escaping — dependency-free like
/// the manifest parser, and the schema is three fields plus details.
fn print_json(all: &[(String, String, Vec<Warning>)]) {
    fn esc(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push(c),
            }
        }
        out
    }
    let mut items = Vec::new();
    for (file, ws) in all.iter().map(|(f, _, ws)| (f, ws)) {
        for w in ws {
            let details: Vec<String> = w
                .details
                .iter()
                .map(|d| format!("\"{}\"", esc(d)))
                .collect();
            items.push(format!(
                "{{\"rule\":\"{}\",\"file\":\"{}\",\"line\":{},\"message\":\"{}\",\"details\":[{}]}}",
                w.rule,
                esc(file),
                w.line,
                esc(&w.message),
                details.join(",")
            ));
        }
    }
    println!("[{}]", items.join(","));
}
/// Adapt a lint warning to the shared `Diagnostic` model for human rendering.
/// The lint still owns its JSON schema and fix application; this conversion
/// only supplies the docket's ITEM / FAULT / EVIDENCE / REMEDY / STATUS rows.
fn to_diagnostic(w: &Warning, source: &str) -> Diagnostic {
    let prefix = format!("warning[{}]: ", w.rule);
    let message = w.message.strip_prefix(&prefix).unwrap_or(&w.message);
    let span = match &w.fix {
        Some(fix) => Span {
            start: fix.start,
            end: fix.end,
        },
        None => span_for_line(source, w.line),
    };
    let mut diag = Diagnostic::warning(message)
        .with_code(w.rule)
        .with_span(span, "here");
    for detail in &w.details {
        diag = diag.with_note(detail.clone());
    }
    if let Some(fix) = &w.fix {
        diag = diag.with_suggestion(Suggestion {
            message: format!("replace with `{}`", fix.replacement),
            replacement: fix.replacement.clone(),
            span: Span {
                start: fix.start,
                end: fix.end,
            },
        });
    }
    diag
}

fn span_for_line(source: &str, line: usize) -> Span {
    let mut start = 0usize;
    for _ in 1..line.max(1) {
        match source[start..].find('\n') {
            Some(rel) => start += rel + 1,
            None => break,
        }
    }
    let end = source[start..]
        .find('\n')
        .map(|rel| start + rel)
        .unwrap_or(source.len());
    Span { start, end }
}
