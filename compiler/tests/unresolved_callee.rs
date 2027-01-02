use compiler::backends::{compile, BackendKind, BackendOptions};
use compiler::diagnostics::Span;
use compiler::hir::Ty;
use compiler::nir::instr::Instr;
use compiler::nir::module::{Block, NirFunction, NirModule};
use compiler::nir::types::{FuncId, FuncSig, Mode, NirTy};

fn module_with_unresolved_call() -> (NirModule, Span) {
    let mut module = NirModule::new();
    let function_id = module.new_func_id();
    let block_id = module.new_block_id();
    let earlier_id = module.new_value_id();
    let result_id = module.new_value_id();
    let span = Span { start: 5, end: 12 };

    let mut function = NirFunction::new(
        function_id,
        "main".to_string(),
        FuncSig::new(Vec::new(), NirTy::native(Ty::Int), Mode::Native),
        "main".to_string(),
        false,
    );
    function
        .source_spans
        .insert(earlier_id, Span { start: 1, end: 2 });
    function.source_spans.insert(result_id, span.clone());

    let mut block = Block::new(block_id);
    block.add_instr(Instr::Const {
        dst: earlier_id,
        value: compiler::nir::instr::ConstValue::Int(0),
        ty: NirTy::native(Ty::Int),
    });
    block.add_instr(Instr::Call {
        dst: result_id,
        func: FuncId::UNRESOLVED,
        args: Vec::new(),
        ret_ty: NirTy::native(Ty::Int),
    });
    block.set_terminator(Instr::Return {
        val: Some(result_id),
    });
    function.blocks.push(block);
    module.add_function(function);
    (module, span)
}

#[test]
fn unresolved_callee_is_a_located_error_on_native_backends() {
    let (module, expected_span) = module_with_unresolved_call();

    for backend in [BackendKind::Cranelift, BackendKind::Llvm] {
        let error = compile(backend, &module, &BackendOptions::default())
            .expect_err("an unresolved callee must not produce native code");
        assert_eq!(
            error.span,
            Some(expected_span.clone()),
            "{backend:?}: {error}"
        );
        assert!(
            error.message.contains("unresolved callee"),
            "{backend:?}: {error}"
        );
    }
}

#[test]
fn unresolved_function_reference_is_a_located_error_on_native_backends() {
    for backend in [BackendKind::Cranelift, BackendKind::Llvm] {
        let mut module = NirModule::new();
        let function_id = module.new_func_id();
        let block_id = module.new_block_id();
        let result_id = compiler::nir::types::ValueId(0);
        let span = Span { start: 40, end: 48 };
        let mut function = NirFunction::new(
            function_id,
            "main".to_string(),
            FuncSig::new(Vec::new(), NirTy::native(Ty::Unit), Mode::Native),
            "main".to_string(),
            false,
        );
        function.source_spans.insert(result_id, span.clone());

        let mut block = Block::new(block_id);
        block.add_instr(Instr::FuncRef {
            dst: result_id,
            func: FuncId::UNRESOLVED,
            ty: NirTy::native(Ty::Fn(Vec::new(), Box::new(Ty::Unit))),
        });
        block.set_terminator(Instr::Return { val: None });
        function.blocks.push(block);
        module.add_function(function);

        let error = compile(backend, &module, &BackendOptions::default())
            .expect_err("an unresolved function reference must not produce native code");
        assert_eq!(error.span, Some(span.clone()), "{backend:?}: {error}");
        assert!(
            error.message.contains("unresolved callee"),
            "{backend:?}: {error}"
        );
    }
}

#[test]
fn unsupported_native_block_parameter_is_located_before_lowering() {
    let mut module = NirModule::new();
    let function_id = module.new_func_id();
    let entry_id = module.new_block_id();
    let body_id = module.new_block_id();
    let value_id = module.new_value_id();
    let span = Span { start: 20, end: 24 };
    let mut function = NirFunction::new(
        function_id,
        "main".to_string(),
        FuncSig::new(Vec::new(), NirTy::native(Ty::Error), Mode::Native),
        "main".to_string(),
        false,
    );
    function.source_spans.insert(value_id, span.clone());

    let mut entry = Block::new(entry_id);
    entry.set_terminator(Instr::Branch { target: body_id });
    let mut body = Block::new(body_id);
    body.params.push((value_id, NirTy::native(Ty::Error)));
    body.set_terminator(Instr::Return {
        val: Some(value_id),
    });
    function.blocks.extend([entry, body]);
    module.add_function(function);

    let error = compile(BackendKind::Cranelift, &module, &BackendOptions::default())
        .expect_err("an unsupported block parameter must not reach lowering");
    assert_eq!(error.span, Some(span));
    assert!(
        error.message.contains("no supported native representation"),
        "{error}"
    );
}

#[test]
fn unsupported_non_entry_block_parameters_are_located_on_native_backends() {
    let mut module = NirModule::new();
    let function_id = module.new_func_id();
    let entry_id = module.new_block_id();
    let body_id = module.new_block_id();
    let value_id = module.new_value_id();
    let span = Span { start: 30, end: 34 };
    let mut function = NirFunction::new(
        function_id,
        "main".to_string(),
        FuncSig::new(Vec::new(), NirTy::native(Ty::Int), Mode::Native),
        "main".to_string(),
        false,
    );
    function.source_spans.insert(value_id, span.clone());

    let mut entry = Block::new(entry_id);
    entry.set_terminator(Instr::Branch { target: body_id });
    let mut body = Block::new(body_id);
    body.params.push((value_id, NirTy::native(Ty::Int)));
    body.set_terminator(Instr::Return {
        val: Some(value_id),
    });
    function.blocks.extend([entry, body]);
    module.add_function(function);

    for backend in [BackendKind::Cranelift, BackendKind::Llvm] {
        let error = compile(backend, &module, &BackendOptions::default())
            .expect_err("native backends do not support non-entry block parameters");
        assert_eq!(error.span, Some(span.clone()), "{backend:?}: {error}");
        assert!(error.message.contains("parameters"), "{error}");
    }
}
