use compiler::backends::{self, llvm::emit_llvm_ir, ArtifactFormat, BackendKind, BackendOptions};
use compiler::diagnostics::DiagnosticSink;
use compiler::{lexer, parser, resolver, typeck};
use std::process::Command;

fn clang_available() -> bool {
    Command::new("clang")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn lower(source: &str) -> compiler::nir::module::NirModule {
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parser::parse(&tokens, &mut sink);
    let program = resolver::resolve(program, &mut sink);
    let module = typeck::typecheck(program, &mut sink);
    assert!(!sink.has_errors(), "LLVM smoke fixture failed to typecheck");
    compiler::nir::lowering::lower(module)
}

#[test]
fn emits_scalar_calls_and_control_flow_as_llvm_ir() {
    let module = lower(
        "fn add(a: Int, b: Int) -> Int:\n    a + b\n\nmain():\n    let x = add(20, 22)\n    if x > 40:\n        print(\"{x}\")\n    else:\n        print(\"no\")\n",
    );
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit LLVM IR");

    assert!(ir.contains("define internal i64 @add(i64 %arg0, i64 %arg1)"));
    assert!(ir.contains("define void @noctivue_main()"));
    assert!(ir.contains("br i1"));
    assert!(ir.contains("call i64 @add"));
    assert!(ir.contains("noct_str_"));
    assert!(ir.contains("call void @noctivue_rt_print"));
}

#[test]
fn lowers_phi_values_through_predecessor_edges() {
    let module = lower(
        "main() -> Int:\n    var value = 1\n    if value > 0:\n        value = 42\n    else:\n        value = 13\n    value\n",
    );
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit LLVM IR");
    assert!(ir
        .lines()
        .any(|line| line.starts_with('e') && line.ends_with(':')));
    assert!(ir.contains("store i64"));
    assert!(ir.contains("br label %b"));
}

#[test]
fn rejects_unimplemented_aggregate_lowering_explicitly() {
    let module = lower(
        "struct Point:\n    x: Int\n\nmain():\n    let point = Point { x: 42 }\n    print(\"{point.x}\")\n",
    );
    let error = emit_llvm_ir(&module, &BackendOptions::default())
        .expect_err("aggregate lowering should fail until implemented");
    assert!(
        error.to_string().contains("not yet supported"),
        "unexpected aggregate diagnostic: {error}"
    );
}

#[test]
fn emits_a_native_object_when_clang_is_available() {
    if !clang_available() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install Clang to validate LLVM object emission"
        );
        eprintln!("skipping LLVM object smoke: clang is not installed");
        return;
    }

    let module = lower(
        "main() -> Int:\n    var value = 1\n    if value > 0:\n        value = 42\n    else:\n        value = 13\n    value\n",
    );
    let artifact = backends::compile(BackendKind::Llvm, &module, &BackendOptions::default())
        .expect("compile through LLVM backend");
    assert_eq!(artifact.format, ArtifactFormat::NativeObject);
    assert!(!artifact.target.is_empty());
    assert!(!artifact.bytes.is_empty());
}
