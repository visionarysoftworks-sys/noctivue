//! Report-only preflight for legacy Noctivue source conversion.

use compiler::ast::{
    BinOp, Expr, FunctionBody, FunctionDecl, FunctionEffect, Item, Literal, MatchBody, MatchStmt,
    Pattern, Stmt, TypeExpr, UnaryOp,
};
use compiler::diagnostics::{DiagnosticSink, Span};
use compiler::lexer::{Spanned, Token};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

struct SourceEdit {
    name: String,
    start: usize,
    end: usize,
    replacement: String,
}

struct ReviewItem {
    name: String,
    start: usize,
    end: usize,
    reason: String,
}

#[derive(Clone, Copy)]
enum Visibility {
    Public,
    LegacyExport,
    Private,
    LegacyDefault,
}

enum Mode {
    Report,
    Apply,
}

pub fn run(args: &[String]) -> i32 {
    let mut mode = None;
    let mut output_path = None;
    let mut paths = Vec::new();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--report" if mode.is_none() => mode = Some(Mode::Report),
            "--apply" if mode.is_none() => mode = Some(Mode::Apply),
            "--output" => {
                if output_path.is_some() {
                    eprintln!("noct convert: `--output` may be specified only once");
                    return 2;
                }
                index += 1;
                let Some(path) = args.get(index) else {
                    eprintln!("noct convert: `--output` requires a destination path");
                    print_help();
                    return 2;
                };
                output_path = Some(PathBuf::from(path));
            }
            "-h" | "--help" => {
                print_help();
                return 0;
            }
            value if value.starts_with('-') => {
                eprintln!("noct convert: unknown option `{value}`");
                print_help();
                return 2;
            }
            path => paths.push(path),
        }
        index += 1;
    }

    let Some(mode) = mode else {
        eprintln!("noct convert: choose `--report` or `--apply`");
        print_help();
        return 2;
    };
    if paths.is_empty() {
        eprintln!("noct convert: provide one or more .nv files");
        print_help();
        return 2;
    }
    let applying = matches!(mode, Mode::Apply);
    if applying && (paths.len() != 1 || output_path.is_none()) {
        eprintln!("noct convert --apply: provide exactly one input and an --output path");
        print_help();
        return 2;
    }
    if !applying && output_path.is_some() {
        eprintln!("noct convert --report does not accept `--output`");
        print_help();
        return 2;
    }
    if let Some(output) = &output_path {
        if output.extension().and_then(|extension| extension.to_str()) != Some("nv") {
            eprintln!("noct convert: output path must use the .nv extension");
            return 2;
        }
        if output.exists() {
            eprintln!(
                "noct convert: refusing to overwrite existing output `{}`",
                output.display()
            );
            return 2;
        }
    }

    let mut files = Vec::with_capacity(paths.len());
    let mut parsed = 0usize;
    let mut parse_errors = 0usize;
    let mut conversion_candidates = 0usize;
    let mut manual_review_items = 0usize;
    let mut applied_edits = 0usize;

    for path in paths {
        let source_path = Path::new(path);
        if source_path
            .extension()
            .and_then(|extension| extension.to_str())
            != Some("nv")
        {
            eprintln!("noct convert: `{path}` is not a .nv file");
            return 2;
        }

        let source = match fs::read_to_string(source_path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("noct convert --report: cannot read `{path}`: {error}");
                return 1;
            }
        };

        let mut sink = DiagnosticSink::new();
        let tokens = compiler::lexer::lex(&source, &mut sink);
        let program = compiler::parser::parse(&tokens, &mut sink);
        let diagnostics = sink.diagnostics();
        let file_errors = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity.as_str() == "error")
            .count();

        let mut item_counts = BTreeMap::new();
        for item in &program.items {
            count_item(item, &mut item_counts);
        }

        let mut edits = Vec::new();
        let mut reviews = Vec::new();
        let file_exports_all = program
            .items
            .iter()
            .any(|item| matches!(item, Item::ExportAll(_) | Item::ExportAllExcept(_)));
        if file_errors == 0 {
            for item in &program.items {
                collect_conversions(
                    item,
                    Visibility::LegacyDefault,
                    file_exports_all,
                    &tokens,
                    &source,
                    &mut edits,
                    &mut reviews,
                );
            }
        }
        conversion_candidates += edits.len();
        manual_review_items += reviews.len();

        let (converted_source, source_map) = match apply_edits(&source, &edits) {
            Ok(result) => result,
            Err(error) => {
                eprintln!("noct convert: cannot apply proposed edits for `{path}`: {error}");
                return 1;
            }
        };
        let mut output_written = false;
        if applying && file_errors == 0 && !edits.is_empty() {
            let mut verify_sink = DiagnosticSink::new();
            let verify_tokens = compiler::lexer::lex(&converted_source, &mut verify_sink);
            let _verified = compiler::parser::parse(&verify_tokens, &mut verify_sink);
            let verify_errors = verify_sink
                .diagnostics()
                .iter()
                .filter(|diagnostic| diagnostic.severity.as_str() == "error")
                .count();
            if verify_errors > 0 {
                eprintln!(
                    "noct convert: proposed output for `{path}` did not reparse; no file written"
                );
                return 1;
            }

            let output = output_path.as_ref().expect("apply mode has output path");
            let mut file = match OpenOptions::new().write(true).create_new(true).open(output) {
                Ok(file) => file,
                Err(error) => {
                    eprintln!(
                        "noct convert: cannot create output `{}`: {error}",
                        output.display()
                    );
                    return 1;
                }
            };
            if let Err(error) = file.write_all(converted_source.as_bytes()) {
                match fs::remove_file(output) {
                    Ok(()) => eprintln!(
                        "noct convert: cannot write output `{}`: {error}",
                        output.display()
                    ),
                    Err(cleanup_error) => eprintln!(
                        "noct convert: cannot write output `{}`: {error}; \
                         cleanup also failed: {cleanup_error}",
                        output.display()
                    ),
                }
                return 1;
            }
            output_written = true;
            applied_edits += edits.len();
        }

        let status = if file_errors > 0 {
            parse_errors += 1;
            "parse_error_manual_rewrite"
        } else if applying && output_written && reviews.is_empty() {
            parsed += 1;
            "converted_supported_subset"
        } else if applying && output_written {
            parsed += 1;
            "converted_supported_subset_with_manual_review"
        } else if applying {
            parsed += 1;
            "manual_review_required"
        } else {
            parsed += 1;
            "report_only"
        };
        let diagnostic_values: Vec<Value> = diagnostics
            .iter()
            .map(|diagnostic| {
                serde_json::from_str(&crate::cmd_ast::diag_to_json(diagnostic))
                    .expect("compiler diagnostic JSON is valid")
            })
            .collect();
        let item_counts: Map<String, Value> = item_counts
            .into_iter()
            .map(|(kind, count)| (kind, json!(count)))
            .collect();
        let review_values: Vec<Value> = reviews
            .iter()
            .map(|review| {
                json!({
                    "name": review.name,
                    "source_span": { "start": review.start, "end": review.end },
                    "reason": review.reason,
                })
            })
            .collect();

        files.push(json!({
            "path": path,
            "status": status,
            "top_level_item_counts": item_counts,
            "import_count": program.imports.len(),
            "parse_error_count": file_errors,
            "diagnostics": diagnostic_values,
            "automatic_conversion_candidates": edits.len(),
            "manual_review_items": review_values,
            "source_map": source_map,
            "output_path": if output_written {
                output_path.as_ref().map(|output| output.display().to_string())
            } else {
                None
            },
        }));
    }

    println!(
        "{}",
        serde_json::to_string_pretty(&json!({
            "mode": if applying { "apply" } else { "report_only" },
            "conversion_applied": applied_edits > 0,
            "source_changes": applied_edits,
            "summary": {
                "files": files.len(),
                "parsed": parsed,
                "parse_error_files": parse_errors,
                "manual_review_items": manual_review_items,
                "automatic_conversion_candidates": conversion_candidates,
                "automatic_conversions": applied_edits,
            },
            "files": files,
        }))
        .expect("converter report serializes")
    );

    if parse_errors == 0 && (!applying || (applied_edits > 0 && manual_review_items == 0)) {
        0
    } else {
        1
    }
}

fn collect_conversions(
    item: &Item,
    visibility: Visibility,
    file_exports_all: bool,
    tokens: &[Spanned<Token>],
    source: &str,
    edits: &mut Vec<SourceEdit>,
    reviews: &mut Vec<ReviewItem>,
) {
    match item {
        Item::Export(inner) => collect_conversions(
            inner,
            Visibility::LegacyExport,
            file_exports_all,
            tokens,
            source,
            edits,
            reviews,
        ),
        Item::Public(inner) => collect_conversions(
            inner,
            if matches!(visibility, Visibility::LegacyExport) {
                Visibility::LegacyExport
            } else {
                Visibility::Public
            },
            file_exports_all,
            tokens,
            source,
            edits,
            reviews,
        ),
        Item::Private(inner) => collect_conversions(
            inner,
            Visibility::Private,
            file_exports_all,
            tokens,
            source,
            edits,
            reviews,
        ),
        Item::Function(function) if function.effect == FunctionEffect::Unspecified => {
            convert_function(
                function,
                visibility,
                file_exports_all,
                tokens,
                source,
                edits,
                reviews,
            );
        }
        Item::BareDecl(declaration) => add_manual_review(
            &declaration.name,
            &declaration.span,
            "bare declaration role must be resolved before automatic migration",
            reviews,
        ),
        Item::Struct(declaration) => convert_struct(
            declaration,
            visibility,
            file_exports_all,
            tokens,
            source,
            edits,
            reviews,
        ),
        Item::Enum(declaration) => add_manual_review(
            &declaration.name,
            &declaration.span,
            "legacy enum declarations require manual migration",
            reviews,
        ),
        Item::Trait(declaration) => add_manual_review(
            &declaration.name,
            &declaration.span,
            "legacy trait declarations require manual migration",
            reviews,
        ),
        Item::Impl(declaration) => add_manual_review(
            "impl",
            &declaration.span,
            "legacy impl blocks require manual migration",
            reviews,
        ),
        Item::Task(declaration) => add_manual_review(
            &declaration.name,
            &declaration.span,
            "task declarations require manual migration",
            reviews,
        ),
        Item::Alias(declaration) => add_manual_review(
            &declaration.name,
            &declaration.span,
            "type aliases require manual migration",
            reviews,
        ),
        Item::Derive(declaration) => add_manual_review(
            &declaration.target,
            &declaration.span,
            "derive declarations require manual migration",
            reviews,
        ),
        Item::Const(declaration) => add_manual_review(
            "const",
            &declaration.span,
            "constant declarations require manual migration",
            reviews,
        ),
        Item::Static(declaration) => add_manual_review(
            "static",
            &declaration.span,
            "static declarations require manual migration",
            reviews,
        ),
        Item::Mod(declaration) => add_manual_review(
            &declaration.name,
            &declaration.span,
            "module declarations require manual migration",
            reviews,
        ),
        Item::UiModel(declaration) => add_manual_review(
            &declaration.name,
            &declaration.span,
            "UI model declarations require provider-aware manual migration",
            reviews,
        ),
        Item::UiPulse(declaration) => add_manual_review(
            &declaration.name,
            &declaration.span,
            "UI pulse declarations require provider-aware manual migration",
            reviews,
        ),
        Item::UiSurface(declaration) => add_manual_review(
            &declaration.name,
            &declaration.span,
            "UI surface declarations require provider-aware manual migration",
            reviews,
        ),
        Item::UiBind(declaration) => add_manual_review(
            "bind",
            &declaration.span,
            "UI bind declarations require provider-aware manual migration",
            reviews,
        ),
        Item::ReExport(import) => add_manual_review(
            &import.path.join("::"),
            &import.span,
            "legacy re-exports require manual migration",
            reviews,
        ),
        Item::ExportAll(declaration) => add_manual_review(
            "export *",
            &declaration.span,
            "file-wide exports require manual migration",
            reviews,
        ),
        Item::ExportAllExcept(declaration) => add_manual_review(
            "export * except",
            &declaration.span,
            "file-wide exports require manual migration",
            reviews,
        ),
        item if matches!(visibility, Visibility::LegacyExport) => add_manual_review(
            "exported declaration",
            &item_span(item),
            "legacy `export` on this declaration is not automatically converted",
            reviews,
        ),
        _ => {}
    }
}

fn item_span(item: &Item) -> Span {
    match item {
        Item::BareDecl(declaration) => declaration.span.clone(),
        Item::UiModel(declaration) => declaration.span.clone(),
        Item::UiPulse(declaration) | Item::Function(declaration) => declaration.span.clone(),
        Item::UiSurface(declaration) => declaration.span.clone(),
        Item::UiBind(declaration) => declaration.span.clone(),
        Item::Task(declaration) => declaration.span.clone(),
        Item::Struct(declaration) => declaration.span.clone(),
        Item::Enum(declaration) => declaration.span.clone(),
        Item::Trait(declaration) => declaration.span.clone(),
        Item::Impl(declaration) => declaration.span.clone(),
        Item::Alias(declaration) => declaration.span.clone(),
        Item::Derive(declaration) => declaration.span.clone(),
        Item::Const(declaration) => declaration.span.clone(),
        Item::Static(declaration) => declaration.span.clone(),
        Item::Mod(declaration) => declaration.span.clone(),
        Item::ReExport(declaration) => declaration.span.clone(),
        Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => item_span(inner),
        Item::ExportAll(declaration) => declaration.span.clone(),
        Item::ExportAllExcept(declaration) => declaration.span.clone(),
    }
}

fn add_manual_review(name: &str, span: &Span, reason: &str, reviews: &mut Vec<ReviewItem>) {
    reviews.push(ReviewItem {
        name: name.to_string(),
        start: span.start,
        end: span.end,
        reason: reason.to_string(),
    });
}

fn convert_struct(
    declaration: &compiler::ast::StructDecl,
    visibility: Visibility,
    file_exports_all: bool,
    tokens: &[Spanned<Token>],
    source: &str,
    edits: &mut Vec<SourceEdit>,
    reviews: &mut Vec<ReviewItem>,
) {
    let reject = |reason: &str, reviews: &mut Vec<ReviewItem>| {
        add_manual_review(&declaration.name, &declaration.span, reason, reviews);
    };

    if !declaration.generic_params.is_empty() {
        reject(
            "generic struct declarations require manual migration",
            reviews,
        );
        return;
    }
    if declaration.repr_c {
        reject("C-layout structs require manual migration", reviews);
        return;
    }
    if declaration.fields.is_empty() {
        reject("empty structs cannot become non-empty archetypes", reviews);
        return;
    }
    if declaration
        .fields
        .iter()
        .any(|field| !is_supported_struct_type(&field.ty))
    {
        reject(
            "struct field types include syntax outside the conservative migration subset",
            reviews,
        );
        return;
    }
    if matches!(visibility, Visibility::LegacyDefault) && file_exports_all {
        reject(
            "file-wide export directives make legacy visibility ambiguous",
            reviews,
        );
        return;
    }
    let Some(token_index) = tokens.iter().position(|token| {
        token.span.start == declaration.span.start && matches!(&token.node, Token::Struct)
    }) else {
        reject(
            "struct keyword span could not be matched to source tokens",
            reviews,
        );
        return;
    };
    let token = &tokens[token_index];
    let (start, replacement) = match visibility {
        Visibility::Public => (token.span.start, "archetype"),
        Visibility::LegacyExport => {
            let Some(export_span) = previous_export_span(tokens, token_index) else {
                reject(
                    "export wrapper could not be matched to a source token",
                    reviews,
                );
                return;
            };
            let Some(gap) = source.get(export_span.end..token.span.start) else {
                reject("export source span is invalid", reviews);
                return;
            };
            if !gap.chars().all(char::is_whitespace) {
                reject(
                    "comments or modifiers between `export` and `struct` require review",
                    reviews,
                );
                return;
            }
            (export_span.start, "archetype")
        }
        Visibility::Private | Visibility::LegacyDefault => (token.span.start, "private archetype"),
    };
    edits.push(SourceEdit {
        name: declaration.name.clone(),
        start,
        end: token.span.end,
        replacement: replacement.to_string(),
    });
}

fn is_supported_struct_type(ty: &TypeExpr) -> bool {
    match ty {
        TypeExpr::Named(_, arguments, _) => arguments.is_empty(),
        TypeExpr::Tuple(elements, _) => elements.iter().all(is_supported_struct_type),
        TypeExpr::Collection(element, _) | TypeExpr::FixedArray(element, _, _) => {
            is_supported_struct_type(element)
        }
        TypeExpr::Pointer(_, _, _)
        | TypeExpr::Reference(_, _, _)
        | TypeExpr::Function(_, _, _)
        | TypeExpr::CFunction(_, _, _) => false,
    }
}

fn convert_function(
    function: &FunctionDecl,
    visibility: Visibility,
    file_exports_all: bool,
    tokens: &[Spanned<Token>],
    source: &str,
    edits: &mut Vec<SourceEdit>,
    reviews: &mut Vec<ReviewItem>,
) {
    let reject = |reason: &str, reviews: &mut Vec<ReviewItem>| {
        reviews.push(ReviewItem {
            name: function.name.clone(),
            start: function.span.start,
            end: function.span.end,
            reason: reason.to_string(),
        });
    };

    if function.name == "main" {
        reject("entry-point effect must be reviewed manually", reviews);
        return;
    }
    if function.is_async
        || function.extern_abi.is_some()
        || function.link_name.is_some()
        || function.is_c_abi_export
        || function.is_managed
    {
        reject(
            "async, managed, and foreign functions are not auto-converted",
            reviews,
        );
        return;
    }
    if !function.generic_params.is_empty()
        || function.params.iter().any(|param| param.default.is_some())
    {
        reject(
            "generic functions and default parameters require manual review",
            reviews,
        );
        return;
    }
    if function
        .params
        .iter()
        .any(|parameter| !is_primitive_type(&parameter.ty))
        || function
            .return_ty
            .as_ref()
            .is_some_and(|return_type| !is_primitive_type(return_type))
    {
        reject(
            "non-primitive function types may use overloaded or effectful operators",
            reviews,
        );
        return;
    }
    if matches!(visibility, Visibility::LegacyDefault) && file_exports_all {
        reject(
            "file-wide export directives make legacy visibility ambiguous",
            reviews,
        );
        return;
    }

    let parameter_names: HashSet<String> = function
        .params
        .iter()
        .map(|parameter| parameter.name.clone())
        .collect();
    if !is_proven_pure_function(function, &parameter_names) {
        reject(
            "body contains effects or a construct outside the conservative pure subset",
            reviews,
        );
        return;
    }

    let statement_edits = match &function.body {
        FunctionBody::Block(block) => {
            match local_statement_edits(&function.name, block, tokens, source) {
                Ok(edits) => edits,
                Err(reason) => {
                    reject(reason, reviews);
                    return;
                }
            }
        }
        FunctionBody::Expr(_) => Vec::new(),
    };

    let match_edits = match &function.body {
        FunctionBody::Block(block) => match block.stmts.as_slice() {
            [Stmt::Match(statement)] => {
                let Some(token) = tokens.iter().find(|token| {
                    token.span.start == statement.span.start && matches!(&token.node, Token::Match)
                }) else {
                    reject(
                        "match keyword span could not be matched to source tokens",
                        reviews,
                    );
                    return;
                };
                let mut wildcard_spans = Vec::new();
                for arm in &statement.arms {
                    if let Pattern::Wildcard(span) = &arm.pattern {
                        if source.get(span.start..span.end) != Some("_") {
                            reject(
                                "wildcard pattern span could not be matched to source",
                                reviews,
                            );
                            return;
                        }
                        wildcard_spans.push(span.clone());
                    }
                }
                Some((token.span.clone(), wildcard_spans))
            }
            _ => None,
        },
        FunctionBody::Expr(_) => None,
    };

    let Some(function_token_index) = tokens.iter().position(|token| {
        token.span.start == function.span.start && matches!(&token.node, Token::Fn)
    }) else {
        reject(
            "function keyword span could not be matched to source tokens",
            reviews,
        );
        return;
    };
    let function_token = &tokens[function_token_index];

    let (start, replacement) = match visibility {
        Visibility::Public => (function_token.span.start, "derive".to_string()),
        Visibility::LegacyExport => {
            let Some(export_span) = previous_export_span(tokens, function_token_index) else {
                reject(
                    "export wrapper could not be matched to a source token",
                    reviews,
                );
                return;
            };
            let Some(gap) = source.get(export_span.end..function_token.span.start) else {
                reject("export source span is invalid", reviews);
                return;
            };
            if !gap.chars().all(char::is_whitespace) {
                reject(
                    "comments or modifiers between `export` and `fn` require review",
                    reviews,
                );
                return;
            }
            (export_span.start, "derive".to_string())
        }
        Visibility::Private => (function_token.span.start, "derive".to_string()),
        Visibility::LegacyDefault => (function_token.span.start, "private derive".to_string()),
    };

    edits.push(SourceEdit {
        name: function.name.clone(),
        start,
        end: function_token.span.end,
        replacement,
    });
    edits.extend(statement_edits);

    if let Some((match_span, wildcard_spans)) = match_edits {
        edits.push(SourceEdit {
            name: function.name.clone(),
            start: match_span.start,
            end: match_span.end,
            replacement: "route".to_string(),
        });
        for span in wildcard_spans {
            edits.push(SourceEdit {
                name: function.name.clone(),
                start: span.start,
                end: span.end,
                replacement: "otherwise".to_string(),
            });
        }
    }
}

fn local_statement_edits(
    function_name: &str,
    block: &compiler::ast::Block,
    tokens: &[Spanned<Token>],
    source: &str,
) -> Result<Vec<SourceEdit>, &'static str> {
    let mut edits = Vec::new();
    local_statement_edits_in_block(function_name, block, tokens, source, &mut edits)?;
    Ok(edits)
}

fn local_statement_edits_in_block(
    function_name: &str,
    block: &compiler::ast::Block,
    tokens: &[Spanned<Token>],
    source: &str,
    edits: &mut Vec<SourceEdit>,
) -> Result<(), &'static str> {
    for statement in &block.stmts {
        let (name, span, search_start, replacement) = match statement {
            Stmt::Let(declaration) => (
                declaration.name.as_str(),
                &declaration.span,
                declaration.span.start,
                if declaration.ty.is_some() { "<-" } else { ":" },
            ),
            Stmt::Var(declaration) => (
                declaration.name.as_str(),
                &declaration.span,
                declaration.span.start,
                if declaration.ty.is_some() { "<-" } else { ":" },
            ),
            Stmt::Assign(assignment) => {
                if assignment.op != compiler::ast::AssignOp::Eq {
                    return Err("compound assignments require manual migration");
                }
                let Expr::Ident(target_name, target_span) = &assignment.target else {
                    return Err("non-local assignment targets require manual migration");
                };
                (target_name.as_str(), &assignment.span, target_span.end, ":")
            }
            _ => {
                match statement {
                    Stmt::If(conditional) => {
                        local_statement_edits_in_block(
                            function_name,
                            &conditional.then_block,
                            tokens,
                            source,
                            edits,
                        )?;
                        for (_, block) in &conditional.else_if_clauses {
                            local_statement_edits_in_block(
                                function_name,
                                block,
                                tokens,
                                source,
                                edits,
                            )?;
                        }
                        if let Some(block) = &conditional.else_block {
                            local_statement_edits_in_block(
                                function_name,
                                block,
                                tokens,
                                source,
                                edits,
                            )?;
                        }
                    }
                    Stmt::While(statement) => local_statement_edits_in_block(
                        function_name,
                        &statement.body,
                        tokens,
                        source,
                        edits,
                    )?,
                    Stmt::For(statement) => local_statement_edits_in_block(
                        function_name,
                        &statement.body,
                        tokens,
                        source,
                        edits,
                    )?,
                    _ => {}
                }
                continue;
            }
        };
        let Some(operator) = tokens.iter().find(|token| {
            token.span.start >= search_start
                && token.span.end <= span.end
                && matches!(&token.node, Token::Eq)
        }) else {
            return Err("local binding or update operator could not be matched to source");
        };
        let mut start = operator.span.start;
        if replacement == ":" {
            while start > 0 && matches!(source.as_bytes()[start - 1], b' ' | b'\t') {
                start -= 1;
            }
        }
        edits.push(SourceEdit {
            name: format!("{function_name}.{name}"),
            start,
            end: operator.span.end,
            replacement: replacement.to_string(),
        });
    }
    Ok(())
}

fn is_primitive_type(ty: &TypeExpr) -> bool {
    matches!(
        ty,
        TypeExpr::Named(name, arguments, _)
            if arguments.is_empty()
                && matches!(name.as_str(), "Int" | "Float" | "Bool" | "Char" | "String")
    )
}

fn is_proven_pure_function(function: &FunctionDecl, parameters: &HashSet<String>) -> bool {
    match &function.body {
        FunctionBody::Expr(expression) => is_proven_pure(expression, parameters),
        FunctionBody::Block(block) => match block.stmts.as_slice() {
            [Stmt::Expr(expression)] => is_proven_pure(expression, parameters),
            [Stmt::Return(statement)] => statement
                .value
                .as_ref()
                .is_some_and(|expression| is_proven_pure(expression, parameters)),
            [Stmt::Match(statement)] => is_proven_pure_match(statement, parameters),
            [Stmt::If(conditional)] => is_proven_pure_if(
                &conditional.condition,
                &conditional.then_block,
                &conditional.else_if_clauses,
                conditional.else_block.as_ref(),
                parameters,
            ),
            _ => is_proven_pure_straightline_block(block, parameters),
        },
    }
}

fn is_proven_pure_straightline_block(
    block: &compiler::ast::Block,
    parameters: &HashSet<String>,
) -> bool {
    if block.stmts.is_empty() {
        return false;
    }

    let mut available = parameters.clone();
    let mut mutable = HashSet::new();
    let last = block.stmts.len() - 1;
    for (index, statement) in block.stmts.iter().enumerate() {
        let is_last = index == last;
        match statement {
            Stmt::Let(declaration) if !is_last => {
                if available.contains(&declaration.name)
                    || declaration
                        .ty
                        .as_ref()
                        .is_some_and(|ty| !is_primitive_type(ty))
                    || !is_proven_pure(&declaration.value, &available)
                {
                    return false;
                }
                available.insert(declaration.name.clone());
            }
            Stmt::Var(declaration) if !is_last => {
                if available.contains(&declaration.name)
                    || declaration
                        .ty
                        .as_ref()
                        .is_some_and(|ty| !is_primitive_type(ty))
                    || !is_proven_pure(&declaration.value, &available)
                {
                    return false;
                }
                available.insert(declaration.name.clone());
                mutable.insert(declaration.name.clone());
            }
            Stmt::Assign(assignment) if !is_last => {
                let Expr::Ident(name, _) = &assignment.target else {
                    return false;
                };
                if assignment.op != compiler::ast::AssignOp::Eq
                    || !mutable.contains(name)
                    || !is_proven_pure(&assignment.value, &available)
                {
                    return false;
                }
            }
            Stmt::While(statement) if !is_last => {
                if !is_proven_pure(&statement.condition, &available)
                    || !is_proven_pure_mutation_block(&statement.body, &available, &mutable)
                {
                    return false;
                }
            }
            Stmt::For(statement) if !is_last => {
                if available.contains(&statement.binding)
                    || !is_proven_pure(&statement.iterable, &available)
                {
                    return false;
                }
                let mut loop_available = available.clone();
                loop_available.insert(statement.binding.clone());
                if !is_proven_pure_mutation_block(&statement.body, &loop_available, &mutable) {
                    return false;
                }
            }
            Stmt::Expr(expression) if is_last => {
                return is_proven_pure(expression, &available);
            }
            Stmt::Return(statement) if is_last => {
                return statement
                    .value
                    .as_ref()
                    .is_some_and(|expression| is_proven_pure(expression, &available));
            }
            Stmt::Expr(expression) => {
                if !is_proven_pure(expression, &available) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    false
}

fn is_proven_pure_mutation_block(
    block: &compiler::ast::Block,
    available: &HashSet<String>,
    mutable: &HashSet<String>,
) -> bool {
    block.stmts.iter().all(|statement| match statement {
        Stmt::Assign(assignment) => {
            let Expr::Ident(name, _) = &assignment.target else {
                return false;
            };
            assignment.op == compiler::ast::AssignOp::Eq
                && mutable.contains(name)
                && is_proven_pure(&assignment.value, available)
        }
        Stmt::If(conditional) => {
            is_proven_pure(&conditional.condition, available)
                && is_proven_pure_mutation_block(&conditional.then_block, available, mutable)
                && conditional
                    .else_if_clauses
                    .iter()
                    .all(|(condition, block)| {
                        is_proven_pure(condition, available)
                            && is_proven_pure_mutation_block(block, available, mutable)
                    })
                && conditional.else_block.as_ref().map_or(true, |block| {
                    is_proven_pure_mutation_block(block, available, mutable)
                })
        }
        Stmt::While(statement) => {
            is_proven_pure(&statement.condition, available)
                && is_proven_pure_mutation_block(&statement.body, available, mutable)
        }
        Stmt::For(statement) => {
            if available.contains(&statement.binding)
                || !is_proven_pure(&statement.iterable, available)
            {
                return false;
            }
            let mut loop_available = available.clone();
            loop_available.insert(statement.binding.clone());
            is_proven_pure_mutation_block(&statement.body, &loop_available, mutable)
        }
        Stmt::Expr(expression) => is_proven_pure(expression, available),
        _ => false,
    })
}

fn is_proven_pure_match(statement: &MatchStmt, parameters: &HashSet<String>) -> bool {
    if !is_proven_pure(&statement.scrutinee, parameters) || statement.arms.len() < 2 {
        return false;
    }

    let mut seen_literals = HashSet::new();
    for (index, arm) in statement.arms.iter().enumerate() {
        if arm.guard.is_some()
            || !matches!(&arm.body, MatchBody::Expr(expr) if is_proven_pure(expr, parameters))
        {
            return false;
        }

        match &arm.pattern {
            Pattern::Wildcard(_) => {
                if index + 1 != statement.arms.len() {
                    return false;
                }
            }
            Pattern::Literal(literal, _) if index + 1 < statement.arms.len() => {
                let key = match literal {
                    Literal::Int(value) => format!("int:{value}"),
                    Literal::Bool(value) => format!("bool:{value}"),
                    Literal::String(value) => format!("string:{value:?}"),
                    Literal::Null => "null".to_string(),
                    Literal::Float(_) | Literal::Char(_) => return false,
                };
                if !seen_literals.insert(key) {
                    return false;
                }
            }
            _ => return false,
        }
    }

    matches!(
        statement.arms.last().map(|arm| &arm.pattern),
        Some(Pattern::Wildcard(_))
    )
}

fn is_proven_pure_if(
    condition: &Expr,
    then_block: &compiler::ast::Block,
    else_if_clauses: &[(Expr, compiler::ast::Block)],
    else_block: Option<&compiler::ast::Block>,
    parameters: &HashSet<String>,
) -> bool {
    is_proven_pure(condition, parameters)
        && is_proven_if_block(then_block, parameters)
        && else_if_clauses.iter().all(|(condition, block)| {
            is_proven_pure(condition, parameters) && is_proven_if_block(block, parameters)
        })
        && else_block.is_some_and(|block| is_proven_if_block(block, parameters))
}

fn is_proven_pure(expression: &Expr, parameters: &HashSet<String>) -> bool {
    match expression {
        Expr::Literal(_, _) => true,
        Expr::Ident(name, _) => parameters.contains(name),
        Expr::Range(range) => {
            is_proven_pure(&range.start, parameters) && is_proven_pure(&range.end, parameters)
        }
        Expr::BinOp(binary) => {
            matches!(
                binary.op,
                BinOp::Add
                    | BinOp::Sub
                    | BinOp::Mul
                    | BinOp::Eq
                    | BinOp::Ne
                    | BinOp::Lt
                    | BinOp::Le
                    | BinOp::Gt
                    | BinOp::Ge
                    | BinOp::And
                    | BinOp::Or
                    | BinOp::BitAnd
                    | BinOp::BitOr
                    | BinOp::BitXor
            ) && is_proven_pure(&binary.left, parameters)
                && is_proven_pure(&binary.right, parameters)
        }
        Expr::UnaryOp(unary) if matches!(unary.op, UnaryOp::Not | UnaryOp::BitNot) => {
            is_proven_pure(&unary.operand, parameters)
        }
        Expr::If(conditional) => is_proven_pure_if(
            &conditional.condition,
            &conditional.then_block,
            &conditional.else_if_clauses,
            conditional.else_block.as_ref(),
            parameters,
        ),
        _ => false,
    }
}

fn is_proven_if_block(block: &compiler::ast::Block, parameters: &HashSet<String>) -> bool {
    match block.stmts.as_slice() {
        [Stmt::Expr(expression)] => is_proven_pure(expression, parameters),
        [Stmt::If(conditional)] => is_proven_pure_if(
            &conditional.condition,
            &conditional.then_block,
            &conditional.else_if_clauses,
            conditional.else_block.as_ref(),
            parameters,
        ),
        _ => false,
    }
}

fn previous_export_span(
    tokens: &[Spanned<Token>],
    function_index: usize,
) -> Option<compiler::diagnostics::Span> {
    let mut index = function_index;
    while index > 0 {
        index -= 1;
        match &tokens[index].node {
            Token::Newline
            | Token::Indent
            | Token::Dedent
            | Token::LineComment(_)
            | Token::BlockComment(_)
            | Token::DocComment(_)
            | Token::ModDocComment(_) => {}
            Token::Export => return Some(tokens[index].span.clone()),
            _ => return None,
        }
    }
    None
}

fn apply_edits(source: &str, edits: &[SourceEdit]) -> Result<(String, Vec<Value>), String> {
    let mut ordered: Vec<&SourceEdit> = edits.iter().collect();
    ordered.sort_by_key(|edit| edit.start);

    let mut previous_end = 0usize;
    for edit in &ordered {
        if edit.start < previous_end || edit.end < edit.start || edit.end > source.len() {
            return Err("source edit spans overlap or exceed the source".to_string());
        }
        if source.get(edit.start..edit.end).is_none() {
            return Err("source edit span does not align with UTF-8 boundaries".to_string());
        }
        previous_end = edit.end;
    }

    let mut output = source.to_string();
    for edit in ordered.iter().rev() {
        output.replace_range(edit.start..edit.end, &edit.replacement);
    }

    let mut offset_delta = 0isize;
    let mut source_map = Vec::with_capacity(ordered.len());
    for edit in ordered {
        let output_start = (edit.start as isize + offset_delta) as usize;
        let output_end = output_start + edit.replacement.len();
        source_map.push(json!({
            "name": edit.name,
            "source_span": { "start": edit.start, "end": edit.end },
            "output_span": { "start": output_start, "end": output_end },
            "replacement": edit.replacement,
        }));
        offset_delta += edit.replacement.len() as isize - (edit.end - edit.start) as isize;
    }
    Ok((output, source_map))
}

fn count_item(item: &Item, counts: &mut BTreeMap<String, usize>) {
    match item {
        Item::Export(inner) => {
            increment(counts, "export_wrapper");
            count_item(inner, counts);
        }
        Item::Public(inner) => {
            increment(counts, "public_wrapper");
            count_item(inner, counts);
        }
        Item::Private(inner) => {
            increment(counts, "private_wrapper");
            count_item(inner, counts);
        }
        Item::BareDecl(_) => increment(counts, "bare_declaration"),
        Item::UiModel(_) => increment(counts, "ui_model"),
        Item::UiPulse(_) => increment(counts, "ui_pulse"),
        Item::UiSurface(_) => increment(counts, "ui_surface"),
        Item::UiBind(_) => increment(counts, "ui_bind"),
        Item::Function(_) => increment(counts, "function"),
        Item::Task(_) => increment(counts, "task"),
        Item::Struct(_) => increment(counts, "struct"),
        Item::Enum(_) => increment(counts, "enum"),
        Item::Trait(_) => increment(counts, "trait"),
        Item::Impl(_) => increment(counts, "impl"),
        Item::Alias(_) => increment(counts, "alias"),
        Item::Derive(_) => increment(counts, "derive"),
        Item::Const(_) => increment(counts, "const"),
        Item::Static(_) => increment(counts, "static"),
        Item::Mod(_) => increment(counts, "module"),
        Item::ReExport(_) => increment(counts, "re_export"),
        Item::ExportAll(_) => increment(counts, "export_all"),
        Item::ExportAllExcept(_) => increment(counts, "export_all_except"),
    }
}

fn increment(counts: &mut BTreeMap<String, usize>, kind: &str) {
    *counts.entry(kind.to_string()).or_default() += 1;
}

fn print_help() {
    eprintln!(
        "usage: noct convert --report <file.nv> [file.nv ...]\n\
         \x20  noct convert --apply <file.nv> --output <new-file.nv>\n\
         Reports parser diagnostics and proposes only proven-pure single-result functions.\n\
         The input is never overwritten; unsupported functions are reported for review."
    );
}
