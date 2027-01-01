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
    let result_id = module.new_value_id();
    let span = Span { start: 5, end: 12 };

    let mut function = NirFunction::new(
        function_id,
        "main".to_string(),
        FuncSig::new(Vec::new(), NirTy::native(Ty::Int), Mode::Native),
        "main".to_string(),
        false,
    );
    function.source_spans.insert(result_id, span.clone());

    let mut block = Block::new(block_id);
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
    }
}
