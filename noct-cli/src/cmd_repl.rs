//! `noct repl` — interactive evaluation on the existing interpreter.
//!
//! [Phase 7 / M6, work item 3] This exposes the M0 interpreter ergonomically;
//! it is not new execution machinery. Each expression is compiled with the
//! definitions entered so far and run through the same frontend + interpreter
//! as `noct run`, so evaluation semantics match `noct run` by construction.
//!
//! Definitions are entered as ordinary colon blocks, terminated by a blank
//! line, and are re-executed for every evaluation. Local `let` bindings made
//! inside an expression do not persist across prompts — a real session
//! scope would need a persistent interpreter and is M6 follow-up work, not
//! something to fake by rewriting the language.

use std::io::{self, BufRead, Write};

use compiler::diagnostics::DiagnosticSink;

fn print_help() {
    println!(
        "noct repl — interactive Noctivue\n\
         \n\
         Enter an expression to print its value.\n\
         Enter a declaration (a line ending in `:`) followed by its indented\n\
         body and a blank line to add it to the session.\n\
         \n\
         Commands:\n\
         :help    this message\n\
         :decls   show session declarations\n\
         :clear   forget all session declarations\n\
         :quit    leave the REPL (also :exit)"
    );
}

/// Compile and run `source`, printing diagnostics on failure. Returns the
/// printed result on success so the caller can decide what to echo.
fn evaluate(source: &str) -> Result<(), ()> {
    let mut sink = DiagnosticSink::new();
    let tokens = compiler::lexer::lex(source, &mut sink);
    let program = compiler::parser::parse(&tokens, &mut sink);
    let program = compiler::resolver::resolve(program, &mut sink);
    let module = compiler::typeck::typecheck(program, &mut sink);
    if sink.has_errors() {
        for d in sink.diagnostics() {
            if d.is_error() {
                eprintln!("error: {} {:?}", d.message, d.labels);
            }
        }
        return Err(());
    }
    let mut interp = interp::Interpreter::new();
    let exit = interp.run(&module, &mut sink);
    if exit != 0 {
        for d in sink.diagnostics() {
            if d.is_error() {
                eprintln!("error: {}", d.message);
            }
        }
        return Err(());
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
    let mut prompt = true;

    loop {
        if prompt {
            print!(">>> ");
            let _ = io::stdout().flush();
        }
        prompt = true;
        let line = match lines.next() {
            Some(Ok(line)) => line,
            Some(Err(e)) => {
                eprintln!("noct repl: read error: {e}");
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
                let n = decls.len();
                decls.clear();
                println!("cleared {n} declaration(s)");
                continue;
            }
            ":decls" => {
                if decls.is_empty() {
                    println!("(no declarations)");
                } else {
                    for decl in &decls {
                        println!("{decl}");
                    }
                }
                continue;
            }
            "" => continue,
            _ => {}
        }

        // A declaration is a colon-terminated header; collect its indented
        // body until a blank line. Anything else is an expression.
        if line.trim_end().ends_with(':') {
            let mut block = vec![line.to_string()];
            loop {
                print!("... ");
                let _ = io::stdout().flush();
                match lines.next() {
                    Some(Ok(next)) if !next.trim().is_empty() => block.push(next),
                    Some(Ok(_)) | None => break,
                    Some(Err(e)) => {
                        eprintln!("noct repl: read error: {e}");
                        return 1;
                    }
                }
            }
            let mut source = decls.join("\n");
            source.push('\n');
            source.push_str(&block.join("\n"));
            source.push('\n');
            source.push_str("main():\n    println(\"ok\")\n");
            match evaluate(&source) {
                Ok(()) => {
                    decls.push(block.join("\n"));
                    println!("defined");
                }
                Err(()) => eprintln!("definition rejected; session unchanged"),
            }
            prompt = false;
            continue;
        }

        let mut source = decls.join("\n");
        source.push('\n');
        // String interpolation is the language's general value-to-text
        // path; `to_string` only accepts a String and would reject Ints.
        source.push_str("main():\n    println(\"{");
        source.push_str(line.trim());
        source.push_str("}\")\n");
        if evaluate(&source).is_err() {
            eprintln!("evaluation failed");
        }
    }
}
