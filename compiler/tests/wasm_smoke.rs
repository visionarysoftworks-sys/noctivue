use compiler::backends::{self, ArtifactFormat, BackendKind, BackendOptions, TargetSpec};
use compiler::diagnostics::DiagnosticSink;
use compiler::{lexer, parser, resolver, typeck};

fn lower(source: &str) -> compiler::nir::NirModule {
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parser::parse(&tokens, &mut sink);
    let program = resolver::resolve(program, &mut sink);
    let module = typeck::typecheck(program, &mut sink);
    assert!(
        !sink.has_errors(),
        "fixture did not typecheck: {:?}",
        sink.diagnostics()
    );
    compiler::nir::lowering::lower(module)
}

#[test]
fn emits_wasm_for_numeric_calls_loops_and_phi_values() {
    let module = lower(
        "fn sum(limit: Int) -> Int:\n    var index = 0\n    var total = 0\n    while index < limit:\n        total = total + index\n        index = index + 1\n    total\n\nextern \"C\" export fn answer() -> Int:\n    sum(5)\n\nmain():\n    return\n",
    );
    let artifact = backends::compile(BackendKind::Wasm, &module, &BackendOptions::default())
        .expect("emit WASM module");

    assert_eq!(artifact.format, ArtifactFormat::WasmModule);
    assert_eq!(artifact.target, "wasm32-unknown-unknown");
    assert!(artifact.bytes.starts_with(b"\0asm\x01\0\0\0"));
}

#[test]
fn wasm_accepts_host_imports_and_string_interpolation() {
    let imported = lower("extern \"C\" fn host(value: Int) -> Int\nmain():\n    return\n");
    let artifact = backends::compile(BackendKind::Wasm, &imported, &BackendOptions::default())
        .expect("emit host import");
    assert!(artifact.bytes.starts_with(b"\0asm\x01\0\0\0"));

    let pointer = lower(
        "extern \"C\" export fn pointer(value: Ptr<Char>) -> Ptr<Char>:\n    value\nmain():\n    return\n",
    );
    let error = backends::compile(BackendKind::Wasm, &pointer, &BackendOptions::default())
        .expect_err("native pointers are not WASM ABI values");
    assert!(error.message.contains("Ptr"));

    let interpolated = lower("main():\n    print(\"{42}\")\n");
    let artifact = backends::compile(BackendKind::Wasm, &interpolated, &BackendOptions::default())
        .expect("emit string interpolation");
    assert!(artifact.bytes.starts_with(b"\0asm\x01\0\0\0"));
}

#[test]
fn wasm_compiles_string_value_equality() {
    let module = lower(
        "main():\n    let left = \"same\"\n    let right = \"same\"\n    print(\"{left == right}\")\n    print(\"{left != right}\")\n",
    );
    let artifact = backends::compile(BackendKind::Wasm, &module, &BackendOptions::default())
        .expect("string equality compares UTF-8 values");
    assert!(artifact.bytes.starts_with(b"\0asm\x01\0\0\0"));
}

#[test]

#[test]
fn wasm_compiles_sizeof_and_alignof_intrinsics() {
    let module = lower("main():\n    let size = sizeof(1)\n    let alignment = alignof(1)\n");
    let artifact = backends::compile(BackendKind::Wasm, &module, &BackendOptions::default())
        .expect("emit WASM layout intrinsics");
    assert!(artifact.bytes.starts_with(b"\0asm\x01\0\0\0"));
}

fn wasm_compiles_dynamic_list_append() {
    let module = lower(
        "fn append_one() -> [Int]:\n    var values: [Int] = []\n    values = list_append_builtin(values, 2)\n    values\n\nmain():\n    let values = append_one()\n    return\n",
    );
    let artifact = backends::compile(BackendKind::Wasm, &module, &BackendOptions::default())
        .expect("emit dynamic list append");
    assert!(artifact.bytes.starts_with(b"\0asm\x01\0\0\0"));
}

#[test]
fn wasm_rejects_managed_mode_functions() {
    let mut module = lower("main():\n    return\n");
    module.functions[0].sig.mode = compiler::nir::types::Mode::Managed;
    let error = backends::compile(BackendKind::Wasm, &module, &BackendOptions::default())
        .expect_err("managed-mode code requires ARC support");
    assert!(error.message.contains("managed mode"));
}

#[test]
fn wasm_rejects_native_host_target_triples() {
    let module = lower("main():\n    return\n");
    let error = backends::compile(
        BackendKind::Wasm,
        &module,
        &BackendOptions {
            target: TargetSpec::Triple("x86_64-unknown-linux-gnu".to_string()),
            ..BackendOptions::default()
        },
    )
    .expect_err("native triples are not WASM targets");
    assert!(error.message.contains("only wasm32 targets"));
}
