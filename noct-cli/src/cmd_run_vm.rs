//! `noct run-vm` — execute a .nv program via the NIR bytecode VM (M1)

use compiler::diagnostics::{Diagnostic, DiagnosticSink};
use compiler::{lexer, parser, resolver, typeck};

pub fn run(args: &[String]) -> i32 {
    // Multi-file like `noct run` (see cmd_run::read_sources): libraries
    // first, entry point last.
    let separator = args.iter().position(|arg| arg == "--");
    let (command_args, program_args) = match separator {
        Some(index) => (&args[..index], args[index + 1..].to_vec()),
        None => (args, Vec::new()),
    };
    let paths: Vec<&str> = command_args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .map(|s| s.as_str())
        .collect();
    let paths = if paths.is_empty() {
        vec![crate::cmd_run::default_entry_file()]
    } else {
        paths
    };

    let graph = match crate::cmd_run::read_module_graph(&paths) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("{e}");
            return 1;
        }
    };
    let (source, files) = graph.joined_source();

    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(&source, &mut sink);
    let program = parser::parse(&tokens, &mut sink);
    graph.emit_diagnostics(&mut sink);
    if sink.has_errors() {
        crate::cmd_run::print_diagnostics_multi(&files, &source, &sink);
        return 1;
    }
    let program = graph.link(program);
    let program = resolver::resolve(program, &mut sink);
    let module = typeck::typecheck(program, &mut sink);

    // Check for errors before lowering/running — mirrors `noct run`
    // (cmd_run.rs). Without this, the VM path silently ran programs
    // with parse/resolve/typecheck errors instead of reporting them,
    // which is exactly the kind of interp-vs-VM behavioral divergence
    // Phase 2's exit criteria (IMPLEMENTATION_PLAN.md §4) requires
    // to be absent before Phase 3 can start.
    if sink.has_errors() {
        crate::cmd_run::print_diagnostics_multi(&files, &source, &sink);
        return 1;
    }

    // Phase 5/M4: the NIR VM executes functions synchronously — a task
    // call would run inline and `await` would hand back the raw handle
    // instead of the value. Refuse loudly; `noct run` (interpreter)
    // is the task-capable backend.
    if let Some(t) = module.functions.iter().find(|f| f.is_task) {
        eprintln!(
            "error: task `{}` requires the async runtime: `noct run-vm` executes synchronously (see CONCURRENCY.md §7)",
            t.name
        );
        return 1;
    }

    // Lower to NIR
    let nir_module = compiler::nir::lowering::lower(module);

    // Run via VM
    let mut vm = compiler::nir::vm::Vm::new(nir_module);
    vm.set_arguments(program_args);
    match vm.run() {
        Ok(value) => {
            let code = match value {
                compiler::nir::vm::VmValue::Int(code) if (0..=255).contains(&code) => code as i32,
                compiler::nir::vm::VmValue::Int(code) => {
                    sink.emit(
                        Diagnostic::error(format!(
                            "runtime error: main exit code {code} is outside 0..=255"
                        ))
                        .with_code("E1004"),
                    );
                    1
                }
                _ => 0,
            };
            // Print any diagnostics emitted during lowering/execution,
            // matching cmd_run.rs's post-run diagnostic handling.
            if sink.has_errors() {
                crate::cmd_run::print_diagnostics_multi(&files, &source, &sink);
                return 1;
            }
            code
        }
        Err(compiler::nir::vm::VmError::ProcessExit(code)) => {
            let mut stdout = std::io::stdout();
            if let Err(error) = std::io::Write::flush(&mut stdout) {
                eprintln!("runtime error: failed to flush stdout: {error}");
                return 1;
            }
            if !(0..=255).contains(&code) {
                eprintln!("runtime error: exit code {code} is outside 0..=255");
                1
            } else {
                code as i32
            }
        }
        Err(e) => {
            eprintln!("VM error: {}", e);
            1
        }
    }
}
