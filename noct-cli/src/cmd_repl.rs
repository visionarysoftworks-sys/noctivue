//! `noct repl` — interactive evaluation on a persistent interpreter session.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};

use compiler::diagnostics::DiagnosticSink;
use compiler::hir::Ty;
use interp::Value;

const ENTRY: &str = "main";

#[derive(Clone)]
struct Binding {
    name: String,
    ty: Ty,
    value: Value,
    mutable: bool,
}

fn print_help() {
    println!(
        "noct repl — interactive Noctivue\n\
         \n\
         Enter an expression to print its value. Use `let` or `var` to keep\n\
         a local binding between prompts. Declarations use ordinary\n\
         colon blocks, terminated by a blank line. Prior entries are not\n\
         re-executed; failed entries do not commit local or declaration state.\n\
         \n\
         Commands:\n\
         :help    this message\n\
         :decls   show session declarations and bindings\n\
         :clear   forget all session declarations and bindings\n\
         :quit    leave the REPL (also :exit)"
    );
}

fn compile(source: &str) -> Result<compiler::hir::Module, Vec<String>> {
    let mut sink = DiagnosticSink::new();
    let tokens = compiler::lexer::lex(source, &mut sink);
    let program = compiler::parser::parse(&tokens, &mut sink);
    let program = compiler::resolver::resolve(program, &mut sink);
    let module = compiler::typeck::typecheck(program, &mut sink);
    if sink.has_errors() {
        Err(sink
            .diagnostics()
            .iter()
            .filter(|diagnostic| diagnostic.is_error())
            .map(|diagnostic| format!("{} {:?}", diagnostic.message, diagnostic.labels))
            .collect())
    } else {
        Ok(module)
    }
}

fn report_compile_errors(errors: &[String]) {
    for error in errors {
        eprintln!("error: {error}");
    }
}

fn build_source(
    decls: &[String],
    bindings: &[Binding],
    input: Option<&str>,
    print_expression: bool,
) -> String {
    let mut source = decls.join("\n");
    if !source.is_empty() {
        source.push('\n');
    }

    source.push_str(ENTRY);
    source.push('(');
    for (index, binding) in bindings.iter().enumerate() {
        if index > 0 {
            source.push_str(", ");
        }
        source.push_str(&format!("noct_repl_arg_{index}: {}", binding.ty));
    }
    source.push_str("):\n");

    for (index, binding) in bindings.iter().enumerate() {
        let keyword = if binding.mutable { "var" } else { "let" };
        source.push_str(&format!(
            "    {keyword} {}: {} = noct_repl_arg_{index}\n",
            binding.name, binding.ty
        ));
    }

    match input {
        Some(input) if print_expression => {
            source.push_str("    println(\"{");
            source.push_str(input.trim());
            source.push_str("}\")\n");
        }
        Some(input) => {
            for line in input.lines() {
                source.push_str("    ");
                source.push_str(line.trim_end());
                source.push('\n');
            }
        }
        None => source.push_str("    return\n"),
    }
    source
}

fn entry_function(module: &compiler::hir::Module) -> Option<&compiler::hir::Function> {
    module
        .functions
        .iter()
        .find(|function| function.name == ENTRY)
}

fn new_bindings(module: &compiler::hir::Module, previous_count: usize) -> Vec<Binding> {
    use compiler::hir::items::TypedStmtKind;

    entry_function(module)
        .into_iter()
        .flat_map(|function| function.body.iter().skip(previous_count))
        .filter_map(|statement| match &statement.kind {
            TypedStmtKind::Let { name, ty, .. } => Some(Binding {
                name: name.clone(),
                ty: ty.clone(),
                value: Value::Unit,
                mutable: false,
            }),
            TypedStmtKind::Var { name, ty, .. } => Some(Binding {
                name: name.clone(),
                ty: ty.clone(),
                value: Value::Unit,
                mutable: true,
            }),
            _ => None,
        })
        .collect()
}

fn compile_input(
    decls: &[String],
    bindings: &[Binding],
    input: &str,
) -> Result<(compiler::hir::Module, bool), Vec<String>> {
    use compiler::hir::items::TypedStmtKind;

    let source = build_source(decls, bindings, Some(input), false);
    let module = compile(&source)?;
    let is_expression = entry_function(&module)
        .and_then(|function| function.body.get(bindings.len()))
        .map(|statement| matches!(&statement.kind, TypedStmtKind::Expr(_)))
        .unwrap_or(false);
    if is_expression {
        let source = build_source(decls, bindings, Some(input), true);
        Ok((compile(&source)?, true))
    } else {
        Ok((module, false))
    }
}

fn update_values(bindings: &mut [Binding], values: &HashMap<String, Value>) {
    for binding in bindings {
        if let Some(value) = values.get(&binding.name) {
            binding.value = value.clone();
        }
    }
}

fn input_needs_continuation(input: &str) -> bool {
    let mut parens = 0_i32;
    let mut brackets = 0_i32;
    let mut braces = 0_i32;
    let mut in_string = false;
    let mut escaped = false;
    for ch in input.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' => parens += 1,
            ')' => parens -= 1,
            '[' => brackets += 1,
            ']' => brackets -= 1,
            '{' => braces += 1,
            '}' => braces -= 1,
            _ => {}
        }
    }
    let trimmed = input.trim_end();
    parens > 0
        || brackets > 0
        || braces > 0
        || trimmed.ends_with('=')
        || trimmed.ends_with('+')
        || trimmed.ends_with('-')
        || trimmed.ends_with('*')
        || trimmed.ends_with('/')
        || trimmed.ends_with('%')
        || trimmed.ends_with(',')
}

fn evaluate_input(
    input: &str,
    decls: &[String],
    bindings: &mut Vec<Binding>,
    interpreter: &mut interp::Interpreter,
) -> Result<(), Vec<String>> {
    use compiler::hir::items::TypedStmtKind;

    let (module, _) = compile_input(decls, bindings, input)?;
    let added_bindings = new_bindings(&module, bindings.len());
    let has_assignment = entry_function(&module)
        .map(|function| {
            function
                .body
                .iter()
                .skip(bindings.len())
                .any(|statement| matches!(&statement.kind, TypedStmtKind::Assign { .. }))
        })
        .unwrap_or(false);
    let args = bindings
        .iter()
        .map(|binding| binding.value.clone())
        .collect::<Vec<_>>();
    let mut sink = DiagnosticSink::new();
    let (code, values) = interpreter.run_session(&module, ENTRY, &args, &mut sink);
    if code != 0 {
        print_runtime_errors(&sink);
        eprintln!("evaluation failed");
        return Ok(());
    }

    let mut next_bindings = bindings.clone();
    update_values(&mut next_bindings, &values);
    for mut binding in added_bindings.iter().cloned() {
        let Some(value) = values.get(&binding.name) else {
            eprintln!("evaluation failed: binding was not produced");
            return Ok(());
        };
        binding.value = value.clone();
        next_bindings.push(binding);
    }

    *bindings = next_bindings;
    if !added_bindings.is_empty() {
        println!("defined");
    } else if has_assignment {
        println!("updated");
    }
    Ok(())
}

pub fn run(args: &[String]) -> i32 {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print_help();
        return 0;
    }
    if !args.is_empty() {
        eprintln!("noct repl: no arguments (got {})", args.join(" "));
        return 1;
    }

    println!("noct repl — :help for commands, :quit to leave");
    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    let mut decls: Vec<String> = Vec::new();
    let mut bindings: Vec<Binding> = Vec::new();
    let mut interpreter = interp::Interpreter::new();
    let mut prompt = true;

    loop {
        if prompt {
            print!(">>> ");
            let _ = io::stdout().flush();
        }
        prompt = true;
        let line = match lines.next() {
            Some(Ok(line)) => line,
            Some(Err(error)) => {
                eprintln!("noct repl: read error: {error}");
                return 1;
            }
            None => {
                println!("bye");
                return 0;
            }
        };
        let line = line.trim_end();

        match line.trim() {
            ":quit" | ":exit" => {
                println!("bye");
                return 0;
            }
            ":help" => {
                print_help();
                continue;
            }
            ":clear" => {
                let declaration_count = decls.len();
                let binding_count = bindings.len();
                decls.clear();
                bindings.clear();
                interpreter = interp::Interpreter::new();
                println!(
                    "cleared {declaration_count} declaration(s) and {binding_count} binding(s)"
                );
                continue;
            }
            ":decls" => {
                if decls.is_empty() && bindings.is_empty() {
                    println!("(no declarations or bindings)");
                } else {
                    for decl in &decls {
                        println!("{decl}");
                    }
                    for binding in &bindings {
                        println!("{}: {} = {}", binding.name, binding.ty, binding.value);
                    }
                }
                continue;
            }
            "" => continue,
            _ => {}
        }

        let is_block = line.trim_end().ends_with(':');
        if is_block || input_needs_continuation(line) {
            let mut block = vec![line.to_string()];
            loop {
                print!("... ");
                let _ = io::stdout().flush();
                match lines.next() {
                    Some(Ok(next)) if !next.trim().is_empty() => {
                        block.push(next);
                        if !is_block && !input_needs_continuation(&block.join("\n")) {
                            break;
                        }
                    }
                    Some(Ok(_)) | None => break,
                    Some(Err(error)) => {
                        eprintln!("noct repl: read error: {error}");
                        return 1;
                    }
                }
            }

            let mut candidate_decls = decls.clone();
            candidate_decls.push(block.join("\n"));
            let source = build_source(&candidate_decls, &bindings, None, false);
            match compile(&source) {
                Ok(module) => {
                    let args = bindings
                        .iter()
                        .map(|binding| binding.value.clone())
                        .collect::<Vec<_>>();
                    let mut sink = DiagnosticSink::new();
                    let (code, values) = interpreter.run_session(&module, ENTRY, &args, &mut sink);
                    if code == 0 {
                        decls = candidate_decls;
                        update_values(&mut bindings, &values);
                        println!("defined");
                    } else {
                        print_runtime_errors(&sink);
                        eprintln!("definition rejected; session unchanged");
                    }
                }
                Err(declaration_errors) => {
                    match evaluate_input(&block.join("\n"), &decls, &mut bindings, &mut interpreter)
                    {
                        Ok(()) => {}
                        Err(statement_errors) => {
                            if statement_errors.is_empty() {
                                report_compile_errors(&declaration_errors);
                            } else {
                                report_compile_errors(&statement_errors);
                            }
                            eprintln!("evaluation failed; session unchanged");
                        }
                    }
                }
            }
            prompt = false;
            continue;
        }

        match evaluate_input(line, &decls, &mut bindings, &mut interpreter) {
            Ok(()) => {}
            Err(errors) => {
                report_compile_errors(&errors);
                eprintln!("evaluation failed");
            }
        }
    }
}

fn print_runtime_errors(sink: &DiagnosticSink) {
    use compiler::diagnostics::render::{render_multi, RenderOptions, SourceView};
    let text = render_multi(sink, &SourceView::empty(), &RenderOptions::current());
    if !text.is_empty() {
        eprint!("{text}\n");
    }
}
