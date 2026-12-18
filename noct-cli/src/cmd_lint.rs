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
use std::collections::HashSet;
use std::fs;
use std::path::Path;

use compiler::analysis::doc_comment_for;
use compiler::ast::{
    Block, Expr, FunctionBody, FunctionDecl, ImportDecl, Item, MatchStmt, Pattern, Program, Stmt,
    TypeExpr,
};
use compiler::diagnostics::render::{render_docket, RenderOptions, SourceView};
use compiler::diagnostics::{Diagnostic, Span, Suggestion};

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

    // (file, source, warnings) in argument order — JSON mode needs them buffered.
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
        let warnings = lint_file(file, &source, style_mode);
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

/// Parse `source` (lex+parse only — all rules run pre-typeck by
/// design) and return all warnings. Parse errors never block the
/// rules (the parser returns a partial tree; reporting syntax is
/// `diagnostics`' job, not lint's). L-003, L-004, and L-005 run only when
/// `include_style` is set (default-off style rules).
fn lint_file(path: &str, source: &str, include_style: bool) -> Vec<Warning> {
    let mut sink = compiler::diagnostics::DiagnosticSink::new();
    let tokens = compiler::lexer::lex(source, &mut sink);
    let program = compiler::parser::parse(&tokens, &mut sink);

    let mut out = Vec::new();
    let variants = collect_variant_names(&program);
    check_program(&program, &variants, source, &mut out);
    check_unused_imports(
        &program,
        source,
        &graph_import_exports(path, &program),
        &mut out,
    );
    if include_style {
        check_missing_docs(&program, source, &mut out);
        check_import_style(&program, source, &mut out);
        check_error_convention(&program, source, &mut out);
    }
    // Stable order: by line, then rule id on ties.
    out.sort_by(|a, b| (a.line, a.rule).cmp(&(b.line, b.rule)));
    out
}

struct Warning {
    rule: &'static str,
    line: usize,
    message: String,
    details: Vec<String>,
    fix: Option<Fix>,
}

/// A source-level edit: replace bytes [start, end) with `replacement`.
struct Fix {
    start: usize,
    end: usize,
    replacement: String,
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

fn warn_l001(name: &str, line: usize, span_start: usize) -> Warning {
    Warning {
        rule: "L-001",
        line,
        message: format!(
            "warning[L-001]: `{name}` here is a binding that matches everything, not a test for the `{name}` variant"
        ),
        details: vec![
            "  = note: arms below this one are unreachable".to_string(),
            format!("  = help: match the variant with `{name}():` (or `{name}(x):` for payloads)"),
        ],
        fix: Some(Fix {
            start: span_start,
            end: span_start + name.len(),
            replacement: format!("{name}()"),
        }),
    }
}

fn warn_l002(name: &str, line: usize) -> Warning {
    Warning {
        rule: "L-002",
        line,
        message: format!("warning[L-002]: unused import `{name}`"),
        details: vec![
            format!("  = note: `{name}` is never referenced in this file"),
            "  = help: remove the import or use it".to_string(),
        ],
        fix: None,
    }
}

fn warn_l003(kind: &str, name: &str, line: usize) -> Warning {
    Warning {
        rule: "L-003",
        line,
        message: format!("warning[L-003]: public {kind} `{name}` is missing documentation"),
        details: vec![
            "  = note: public items should carry consecutive `///` doc comments".to_string(),
            "  = help: add `/// ...` lines directly above the item".to_string(),
        ],
        fix: None,
    }
}

/// Visible enum variant names: top-level `Item::Enum` variants plus
/// the four prelude constructors.
fn collect_variant_names(program: &Program) -> HashSet<String> {
    let mut set: HashSet<String> = ["Some", "Ok", "Err", "None"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    for item in &program.items {
        if let Item::Enum(e) = item {
            for v in &e.variants {
                set.insert(v.name.clone());
            }
        }
    }
    set
}

fn line_of(source: &str, offset: usize) -> usize {
    source[..offset.min(source.len())].matches('\n').count() + 1
}

fn check_program(
    program: &Program,
    variants: &HashSet<String>,
    source: &str,
    out: &mut Vec<Warning>,
) {
    for item in &program.items {
        check_item(item, variants, source, out);
    }
}

fn check_item(item: &Item, variants: &HashSet<String>, source: &str, out: &mut Vec<Warning>) {
    match item {
        Item::Function(f) => check_function(f, variants, source, out),
        Item::Task(t) => check_block(&t.body, variants, source, out),
        Item::BareDecl(b) => check_block(&b.body, variants, source, out),
        Item::Impl(ib) => {
            for m in &ib.methods {
                check_function(m, variants, source, out);
            }
        }
        Item::Mod(m) => check_stmts(&m.items, variants, source, out),
        Item::Export(inner) => check_item(inner, variants, source, out),
        // `export *` re-exports names this file already declares, and
        // those declarations are linted by their own `Item::Export`
        // arms above, so there is nothing extra to walk. Stated
        // explicitly rather than left to `_ => {}` so a future change
        // to the form's meaning has to confront this. A bogus name in
        // `export * except x` is not this pass's job: the module
        // graph reports it loudly as E0110.
        Item::ExportAll(_) | Item::ExportAllExcept(_) => {}
        _ => {}
    }
}

fn check_function(
    f: &FunctionDecl,
    variants: &HashSet<String>,
    source: &str,
    out: &mut Vec<Warning>,
) {
    if let FunctionBody::Block(b) = &f.body {
        check_block(b, variants, source, out);
    }
}

fn check_block(block: &Block, variants: &HashSet<String>, source: &str, out: &mut Vec<Warning>) {
    check_stmts(&block.stmts, variants, source, out);
}

fn check_stmts(stmts: &[Stmt], variants: &HashSet<String>, source: &str, out: &mut Vec<Warning>) {
    for stmt in stmts {
        match stmt {
            Stmt::Match(m) => check_match(m, variants, source, out),
            Stmt::If(i) => {
                check_block(&i.then_block, variants, source, out);
                for (_, b) in &i.else_if_clauses {
                    check_block(b, variants, source, out);
                }
                if let Some(b) = &i.else_block {
                    check_block(b, variants, source, out);
                }
            }
            Stmt::While(w) => check_block(&w.body, variants, source, out),
            Stmt::Loop(l) => check_block(&l.body, variants, source, out),
            Stmt::For(f) => check_block(&f.body, variants, source, out),
            Stmt::Function(f) => check_function(f, variants, source, out),
            Stmt::Task(t) => check_block(&t.body, variants, source, out),
            _ => {}
        }
    }
}

fn check_match(m: &MatchStmt, variants: &HashSet<String>, source: &str, out: &mut Vec<Warning>) {
    let last = m.arms.len().saturating_sub(1);
    for (i, arm) in m.arms.iter().enumerate() {
        // Non-final bare-Ident arm naming a visible variant: the trap.
        // (`_` parses as Wildcard, never Ident; trailing arms are out
        // by position — including the `Some(v):`/`None:` idiom.)
        if i < last {
            if let Pattern::Ident(name, span) = &arm.pattern {
                if name != "_" && variants.contains(name) {
                    out.push(warn_l001(name, line_of(source, span.start), span.start));
                }
            }
        }
        // Nested matches hide in arm bodies (block form only —
        // expression bodies contain no statements by construction).
        if let compiler::ast::MatchBody::Block(b) = &arm.body {
            check_block(b, variants, source, out);
        }
    }
}

// ── L-002: unused imports ─────────────────────────────────────────────────────

/// Warn on top-level imports whose bound name never appears in a
/// reference position. Reference positions are expression idents
/// (including callee and member-base positions), type-expression
/// names, struct-literal type names, and generic bounds. NOT
/// references: patterns (they bind), member-field names, argument
/// labels, and declarations. Shadowing errs toward silence.
fn check_unused_imports(
    program: &Program,
    source: &str,
    import_exports: &[Vec<String>],
    out: &mut Vec<Warning>,
) {
    if program.imports.is_empty() {
        return;
    }
    let mut refs: HashSet<String> = HashSet::new();
    for item in &program.items {
        collect_item_refs(item, &mut refs);
    }
    for (import, exports) in program.imports.iter().zip(import_exports.iter()) {
        let bound = import
            .alias
            .clone()
            .unwrap_or_else(|| import.path.last().cloned().unwrap_or_default());
        if bound.is_empty() || bound == "_" {
            continue;
        }
        if refs.contains(&bound) {
            continue;
        }
        // Flattened module imports (`import m` with no alias) expose
        // the target's exports directly: any referenced export marks
        // the import used, so working imports are never flagged.
        if exports.iter().any(|e| refs.contains(e)) {
            continue;
        }
        out.push(warn_l002(&bound, line_of(source, import.span.start)));
    }
}

/// Resolve each import of `program` against the on-disk module graph
/// rooted at `path`, returning the target file's exported item names
/// per import (empty when unresolvable — the textual check above
/// then applies unchanged). Import errors stay the compiler's job;
/// lint only borrows resolution info.
fn graph_import_exports(path: &str, program: &Program) -> Vec<Vec<String>> {
    let empty: Vec<Vec<String>> = program.imports.iter().map(|_| Vec::new()).collect();
    let canonical = match Path::new(path).canonicalize() {
        Ok(p) => p,
        Err(_) => return empty,
    };
    let graph = match compiler::modules::ModuleGraph::load(std::slice::from_ref(&canonical)) {
        Ok(g) => g,
        Err(_) => return empty,
    };
    let Some(importer) = graph.files.iter().find(|f| f.path == canonical) else {
        return empty;
    };
    program
        .imports
        .iter()
        .map(|import| {
            graph
                .resolve_import_decl(importer, import)
                .map(|(target, _)| graph.exported_names(&target))
                .unwrap_or_default()
        })
        .collect()
}

fn collect_item_refs(item: &Item, refs: &mut HashSet<String>) {
    match item {
        Item::Function(f) => {
            for p in &f.params {
                collect_type_refs(&p.ty, refs);
                if let Some(v) = &p.default {
                    collect_expr_refs(v, refs);
                }
            }
            if let Some(t) = &f.return_ty {
                collect_type_refs(t, refs);
            }
            for g in &f.generic_params {
                refs.extend(g.bounds.iter().cloned());
            }
            match &f.body {
                FunctionBody::Block(b) => collect_block_refs(b, refs),
                FunctionBody::Expr(e) => collect_expr_refs(e, refs),
            }
        }
        Item::Task(t) => {
            for p in &t.params {
                collect_type_refs(&p.ty, refs);
                if let Some(v) = &p.default {
                    collect_expr_refs(v, refs);
                }
            }
            collect_block_refs(&t.body, refs);
        }
        // Derive decls name a trait + type only — no references to
        // collect (expansion happens in the resolver, past lint).
        Item::Derive(_) => {}
        Item::BareDecl(b) => collect_block_refs(&b.body, refs),
        Item::Struct(s) => {
            for _ in &s.generic_params {}
            for f in &s.fields {
                collect_type_refs(&f.ty, refs);
            }
        }
        Item::Enum(e) => {
            for v in &e.variants {
                for t in &v.fields {
                    collect_type_refs(t, refs);
                }
            }
        }
        Item::Trait(t) => {
            for m in &t.members {
                for p in &m.params {
                    collect_type_refs(&p.ty, refs);
                }
                if let Some(r) = &m.return_ty {
                    collect_type_refs(r, refs);
                }
            }
        }
        Item::Impl(ib) => {
            if let Some(t) = &ib.for_trait {
                collect_type_refs(t, refs);
            }
            for m in &ib.methods {
                collect_item_refs(&Item::Function(m.clone()), refs);
            }
        }
        Item::Const(c) => {
            collect_type_refs(&c.ty, refs);
            collect_expr_refs(&c.value, refs);
        }
        Item::Static(s) => {
            collect_type_refs(&s.ty, refs);
            collect_expr_refs(&s.value, refs);
        }
        Item::Mod(m) => {
            for s in &m.items {
                collect_stmt_refs(s, refs);
            }
        }
        Item::Export(inner) => collect_item_refs(inner, refs),
        Item::ExportAll(_) => {}
        Item::ExportAllExcept(_) => {}
        Item::ReExport(_) => {} // ReExport wraps ImportDecl, not an Item
    }
}

fn collect_block_refs(block: &Block, refs: &mut HashSet<String>) {
    for s in &block.stmts {
        collect_stmt_refs(s, refs);
    }
}

fn collect_stmt_refs(stmt: &Stmt, refs: &mut HashSet<String>) {
    use compiler::ast::MatchBody;
    match stmt {
        Stmt::Let(l) => {
            if let Some(t) = &l.ty {
                collect_type_refs(t, refs);
            }
            collect_expr_refs(&l.value, refs);
        }
        Stmt::Var(v) => {
            if let Some(t) = &v.ty {
                collect_type_refs(t, refs);
            }
            collect_expr_refs(&v.value, refs);
        }
        Stmt::State(s) => collect_expr_refs(&s.value, refs),
        Stmt::Assign(a) => {
            collect_expr_refs(&a.target, refs);
            collect_expr_refs(&a.value, refs);
        }
        Stmt::Expr(e) => collect_expr_refs(e, refs),
        Stmt::Return(r) => {
            if let Some(v) = &r.value {
                collect_expr_refs(v, refs);
            }
        }
        Stmt::Break(b) => {
            if let Some(v) = &b.value {
                collect_expr_refs(v, refs);
            }
        }
        Stmt::Continue(_) => {}
        Stmt::Defer(d) => collect_expr_refs(&d.value, refs),
        Stmt::If(i) => {
            collect_expr_refs(&i.condition, refs);
            collect_block_refs(&i.then_block, refs);
            for (c, b) in &i.else_if_clauses {
                collect_expr_refs(c, refs);
                collect_block_refs(b, refs);
            }
            if let Some(b) = &i.else_block {
                collect_block_refs(b, refs);
            }
        }
        Stmt::While(w) => {
            collect_expr_refs(&w.condition, refs);
            collect_block_refs(&w.body, refs);
        }
        Stmt::Loop(l) => collect_block_refs(&l.body, refs),
        Stmt::For(f) => {
            collect_expr_refs(&f.iterable, refs);
            collect_block_refs(&f.body, refs);
        }
        Stmt::Match(m) => {
            collect_expr_refs(&m.scrutinee, refs);
            for arm in &m.arms {
                if let Some(g) = &arm.guard {
                    collect_expr_refs(g, refs);
                }
                match &arm.body {
                    MatchBody::Block(b) => collect_block_refs(b, refs),
                    MatchBody::Expr(e) => collect_expr_refs(e, refs),
                }
            }
        }
        Stmt::Unsafe(block) => collect_block_refs(block, refs),
        Stmt::Function(f) => collect_item_refs(&Item::Function(f.clone()), refs),
        Stmt::Task(t) => collect_item_refs(&Item::Task(t.clone()), refs),
        Stmt::Struct(s) => collect_item_refs(&Item::Struct(s.clone()), refs),
        Stmt::BareField(f) => collect_type_refs(&f.ty, refs),
        Stmt::Decl(d) => collect_expr_refs(&d.value, refs),
    }
}

fn collect_expr_refs(expr: &Expr, refs: &mut HashSet<String>) {
    use compiler::ast::{InterpPart, StructField};
    match expr {
        Expr::Literal(_, _) => {}
        Expr::Ident(name, _) => {
            refs.insert(name.clone());
        }
        Expr::Call(c) => {
            collect_expr_refs(&c.callee, refs);
            for a in &c.args {
                collect_expr_refs(&a.value, refs);
            }
            if let Some(b) = &c.trailing_block {
                collect_block_refs(b, refs);
            }
        }
        Expr::Member(m) => {
            // Only the object is a reference; the field name is not.
            collect_expr_refs(&m.object, refs);
        }
        Expr::Index(i) => {
            collect_expr_refs(&i.object, refs);
            collect_expr_refs(&i.index, refs);
        }
        Expr::BinOp(b) => {
            collect_expr_refs(&b.left, refs);
            collect_expr_refs(&b.right, refs);
        }
        Expr::UnaryOp(u) => collect_expr_refs(&u.operand, refs),
        Expr::Cast(c) => collect_expr_refs(&c.expression, refs),
        Expr::Try(t) => collect_expr_refs(&t.expr, refs),
        Expr::Range(r) => {
            collect_expr_refs(&r.start, refs);
            collect_expr_refs(&r.end, refs);
        }
        Expr::StringInterp(s) => {
            for part in &s.parts {
                if let InterpPart::Expr(e) = part {
                    collect_expr_refs(e, refs);
                }
            }
        }
        Expr::StructLit(s) => {
            // The type name IS a reference (constructing needs it).
            refs.insert(s.name.clone());
            for f in &s.fields {
                match f {
                    StructField::Named(_, v) => collect_expr_refs(v, refs),
                    StructField::Spread(e) => collect_expr_refs(e, refs),
                }
            }
        }
        Expr::ListLit(l) => {
            for e in &l.elements {
                collect_expr_refs(e, refs);
            }
        }
        Expr::Tuple(elements, _) => {
            for e in elements {
                collect_expr_refs(e, refs);
            }
        }
        Expr::Closure(c) => collect_expr_refs(&c.body, refs),
        Expr::Spread(s) => collect_expr_refs(&s.expr, refs),
    }
}

fn collect_type_refs(ty: &TypeExpr, refs: &mut HashSet<String>) {
    match ty {
        TypeExpr::Named(name, args, _) => {
            refs.insert(name.clone());
            for a in args {
                collect_type_refs(a, refs);
            }
        }
        TypeExpr::Tuple(elems, _) => {
            for e in elems {
                collect_type_refs(e, refs);
            }
        }
        TypeExpr::Collection(inner, _) => collect_type_refs(inner, refs),
        TypeExpr::FixedArray(inner, _, _) => collect_type_refs(inner, refs),
        TypeExpr::Pointer(inner, _, _) => collect_type_refs(inner, refs),
        TypeExpr::Function(params, ret, _) => {
            for p in params {
                collect_type_refs(p, refs);
            }
            collect_type_refs(ret, refs);
        }
        TypeExpr::CFunction(params, ret, _) => {
            for param in params {
                collect_type_refs(param, refs);
            }
            collect_type_refs(ret, refs);
        }
    }
}

/// Import path → bound-name rendering for messages (alias wins).
#[allow(dead_code)]
fn import_display(path: &[String], alias: &Option<String>) -> String {
    match alias {
        Some(a) => format!("{} as {a}", path.join("::")),
        None => path.join("::"),
    }
}

// ── L-003: missing docs on public items (default-off style rule) ─────────────

/// Warn on `export`-wrapped functions, structs, enums, and traits
/// (plus their members) missing consecutive `///` doc comments.
/// Presence uses the shared `analysis::doc_comment_for` — the same
/// rule hover and `noct doc` render through — so lint never disagrees
/// with the docs. Non-exported items are private and never warn.
fn check_missing_docs(program: &Program, source: &str, out: &mut Vec<Warning>) {
    for item in &program.items {
        // Peel `export` wrappers (`export export …` nests by
        // construction). Anything else is a private item and never
        // warns.
        let mut inner = item;
        let mut public = false;
        while let Item::Export(next) = inner {
            public = true;
            inner = next;
        }
        if !public {
            continue;
        }
        match inner {
            Item::Function(f) => {
                check_doc(source, out, "function", &f.name, f.span.start);
            }
            Item::Struct(s) => {
                check_doc(source, out, "struct", &s.name, s.span.start);
                for field in &s.fields {
                    check_doc(source, out, "struct field", &field.name, field.span.start);
                }
            }
            Item::Enum(e) => {
                check_doc(source, out, "enum", &e.name, e.span.start);
                for variant in &e.variants {
                    check_doc(
                        source,
                        out,
                        "enum variant",
                        &variant.name,
                        variant.span.start,
                    );
                }
            }
            Item::Trait(t) => {
                check_doc(source, out, "trait", &t.name, t.span.start);
                for member in &t.members {
                    check_doc(source, out, "trait method", &member.name, member.span.start);
                }
            }
            // Consts, tasks, mods, impls, derives, and bare decls are
            // out of scope for L-003 (functions/structs/enums/traits
            // plus members only).
            _ => {}
        }
    }
}

fn check_doc(source: &str, out: &mut Vec<Warning>, kind: &str, name: &str, span_start: usize) {
    if doc_comment_for(source, span_start).is_none() {
        out.push(warn_l003(kind, name, line_of(source, span_start)));
    }
}

/// L-004: Prefer whole-module import over 3+ per-item imports from one module.
/// For each module path that has 3+ item imports (e.g., `import m::A`, `import m::B`, `import m::C`),
/// suggest consolidating to a single `import m` (or `import m as alias`).
fn check_import_style(program: &Program, source: &str, out: &mut Vec<Warning>) {
    use std::collections::HashMap;
    // Count item imports per module path
    let mut module_imports: HashMap<Vec<String>, Vec<&ImportDecl>> = HashMap::new();
    for import in &program.imports {
        if import.path.len() >= 2 {
            // This is an item import (module::item), not a module import
            let module_path = import.path[..import.path.len() - 1].to_vec();
            module_imports.entry(module_path).or_default().push(import);
        }
    }
    for (module_path, imports) in module_imports {
        if imports.len() >= 3 {
            // Report on the first import of this group
            let first = imports[0];
            let module_str = module_path.join("::");
            out.push(warn_l004(
                &module_str,
                imports.len(),
                line_of(source, first.span.start),
            ));
        }
    }
}

fn warn_l004(module_path: &str, count: usize, line: usize) -> Warning {
    Warning {
        rule: "L-004",
        line,
        message: format!(
            "warning[L-004]: {count} item imports from `{module_path}` — consider `import {module_path}` instead"
        ),
        details: vec![
            "  = note: whole-module import reduces visual noise and enables re-exports".to_string(),
            format!("  = help: replace with `import {module_path}` and use `{module_path}::Item`"),
        ],
        fix: None,
    }
}

/// L-005: Fallible functions should return `Result<T, String>` or `Result<T, ErrorInfo>`.
/// Flags ad-hoc error types in function return types.
fn check_error_convention(program: &Program, source: &str, out: &mut Vec<Warning>) {
    for item in &program.items {
        check_item_error_convention(item, source, out);
    }
}

fn check_item_error_convention(item: &Item, source: &str, out: &mut Vec<Warning>) {
    match item {
        Item::Function(f) => {
            if let Some(ret) = &f.return_ty {
                check_type_for_adhoc_error(ret, source, out, f.span.start);
            }
        }
        Item::Task(t) => {
            // Tasks return Int handle, not Result
        }
        Item::BareDecl(b) => {
            if let Some(ret) = &b.return_ty {
                check_type_for_adhoc_error(ret, source, out, b.span.start);
            }
        }
        Item::Mod(m) => {
            for s in &m.items {
                check_stmt_error_convention(s, source, out);
            }
        }
        Item::Export(inner) => check_item_error_convention(inner, source, out),
        _ => {}
    }
}

fn check_stmt_error_convention(stmt: &Stmt, source: &str, out: &mut Vec<Warning>) {
    match stmt {
        Stmt::Function(f) => {
            if let Some(ret) = &f.return_ty {
                check_type_for_adhoc_error(ret, source, out, f.span.start);
            }
        }
        Stmt::Task(t) => {
            // Tasks return Int handle, not Result
        }
        _ => {}
    }
}

fn check_type_for_adhoc_error(
    ty: &TypeExpr,
    source: &str,
    out: &mut Vec<Warning>,
    span_start: usize,
) {
    // Check for Result<T, E> where E is not String and not ErrorInfo
    if let TypeExpr::Named(name, args, _) = ty {
        if name == "Result" && args.len() == 2 {
            if let TypeExpr::Named(inner_name, _, _) = &args[1] {
                // Get the last segment (unqualified name) for comparison
                let simple_name = inner_name.split("::").last().unwrap_or(inner_name);
                if simple_name != "String" && simple_name != "ErrorInfo" {
                    out.push(warn_l005(inner_name, line_of(source, span_start)));
                }
            }
        }
    }
}

fn warn_l005(error_type: &str, line: usize) -> Warning {
    Warning {
        rule: "L-005",
        line,
        message: format!(
            "warning[L-005]: fallible function uses ad-hoc error type `{error_type}` — prefer `Result<T, String>` or `Result<T, ErrorInfo>`"
        ),
        details: vec![
            "  = note: stdlib convention is Result<T, String> for fallible functions".to_string(),
            format!("  = help: change `{error_type}` to `String` or use `ErrorInfo`"),
        ],
        fix: None,
    }
}
