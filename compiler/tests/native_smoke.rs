//! Phase 3 Step-1 exit smoke: well-typed straight-line programs lower to
//! NIR and compile to a non-empty native object file.
//!
//! This asserts codegen *accepts* the category and emits bytes — linking
//! those bytes against `runtime-native` and executing them is the next
//! step (`noct build`), not this file.

use compiler::backends::{
    self, ArtifactFormat, BackendKind, BackendOptions, CompilationIntent, OptimizationLevel,
    TargetSpec,
};
use compiler::diagnostics::DiagnosticSink;
use compiler::{lexer, parser, resolver, typeck};
use object::{Object, ObjectSymbol};

fn lower_test_source(case: &str, source: &str) -> compiler::nir::module::NirModule {
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parser::parse(&tokens, &mut sink);
    let program = resolver::resolve(program, &mut sink);
    let module = typeck::typecheck(program, &mut sink);
    assert!(
        !sink.has_errors(),
        "[{case}] fixture failed to typecheck — {:#?}",
        sink.diagnostics()
    );
    compiler::nir::lowering::lower(module)
}

/// Lower `source` through the full frontend to NIR, compile to an object
/// file in a unique temp dir, assert the object is non-empty, and return
/// its path (left on disk for inspection on failure).
fn compile_source_to_object(
    case: &str,
    source: &str,
    options: &BackendOptions,
) -> std::path::PathBuf {
    let nir_module = lower_test_source(case, source);

    let dir = std::env::temp_dir().join(format!(
        "noctivue-native-smoke-{}-{case}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let obj = dir.join(format!("{case}.o"));
    let artifact = backends::compile(BackendKind::Cranelift, &nir_module, options)
        .expect("[{case}] backend compilation failed");
    assert_eq!(artifact.format, ArtifactFormat::NativeObject);
    assert!(
        !artifact.target.is_empty(),
        "backend must identify its target"
    );
    std::fs::write(&obj, artifact.bytes).expect("write emitted object");
    let meta = std::fs::metadata(&obj).expect("stat emitted object");
    assert!(
        meta.len() > 0,
        "[{case}] emitted object file is empty — codegen produced no bytes"
    );
    obj
}

#[test]
fn arithmetic_call_print_and_interp() {
    // Exercises: intra-module Call, Move aliases from `let`, string
    // literal rodata, ToString(Int) + concat from interpolation, Print,
    // and a Unit-returning main (no Cranelift return value).
    // NOTE: `print` takes String only; interpolating keeps the test on the
    // execution path instead of vacuously agreeing on a type error.
    compile_source_to_object(
        "arithmetic",
        "fn add(a: Int, b: Int) -> Int:\n    a + b\n\nmain():\n    let x = add(20, 22)\n    print(\"{x}\")\n",
        &BackendOptions::default(),
    );
}

#[test]
fn ordered_map_with_custom_ord_key_compiles_to_native_object() {
    let source = r#"
trait Ord:
    fn compare(other: Self) -> Int

struct Key:
    value: Int

impl Ord for Key:
    fn compare(other: Key) -> Int:
        self.value - other.value

main() -> Int:
    let map: OrderedMap[Key, Int] = ordered_map_new_builtin()
    let key = Key { value: 7 }
    ordered_map_insert_builtin(map, key, 70)
    ordered_map_release_builtin(map)
    0
"#;
    compile_source_to_object("ordered-map-custom-ord", source, &BackendOptions::default());
}

#[test]
fn ordered_set_compiles_to_native_object() {
    let source = r#"
main() -> Int:
    let set: OrderedSet[Int] = ordered_set_new_builtin()
    ordered_set_insert_builtin(set, 7)
    ordered_set_contains_builtin(set, 7)
    ordered_set_release_builtin(set)
    0
"#;
    compile_source_to_object("ordered-set", source, &BackendOptions::default());
}

#[test]
fn nested_generic_functions_specialize_for_native_codegen() {
    let source = r#"
fn identity[T](value: T) -> T:
    value

fn wrap[T](value: T) -> T:
    identity(value)

fn main() -> Int:
    wrap(42)
"#;
    compile_source_to_object("generic_specialization", source, &BackendOptions::default());
}

#[test]
fn raw_byte_memory_builtins_lower_through_native_backend() {
    compile_source_to_object(
        "raw-byte-memory",
        "fn main() -> Int:\n    let data = alloc_bytes_builtin(4)\n    let resized = realloc_bytes_builtin(data, 8)\n    free_bytes_builtin(resized)\n    0\n",
        &BackendOptions::default(),
    );
}

#[test]
fn byte_buffer_builtins_lower_through_native_backend() {
    compile_source_to_object(
        "byte-buffer",
        "fn main() -> Int:\n    let buffer = byte_buffer_new_builtin(1)\n    byte_buffer_append_builtin(buffer, 65)\n    byte_buffer_append_builtin(buffer, 66)\n    let snapshot = byte_buffer_snapshot_builtin(buffer)\n    let observed = snapshot.length + snapshot[0] + snapshot[1]\n    let previous = byte_buffer_set_builtin(buffer, 1, 67)\n    byte_buffer_release_builtin(buffer)\n    previous + observed\n",
        &BackendOptions::default(),
    );
}

#[test]
fn contract_extend_method_call_lowers_to_native_code() {
    compile_source_to_object(
        "contract-extend-method",
        r#"
contract Show:
    show(self: Int) -> Int

extend Int with Show:
    show(self: Int) -> Int:
        self + 1

derive describe(value: Int) -> Int:
    value.show()

main():
    let result = describe(41)
"#,
        &BackendOptions::default(),
    );
}

#[test]
fn contract_extend_borrowed_struct_field_access_lowers_to_native_code() {
    compile_source_to_object(
        "contract-extend-borrowed-struct",
        r#"
contract Value:
    value(self: &Self) -> Int

archetype Point:
    x: Int

extend Point with Value:
    value(self: &Point) -> Int:
        self.x

derive describe(point: Point) -> Int:
    point.value()

main():
    let point = Point { x: 41 }
    let result = describe(point)
"#,
        &BackendOptions::default(),
    );
}

#[test]
fn closure_parameter_types_are_inferred_and_unsupported_closures_do_not_panic() {
    let source = r#"
main():
    let base = 40
    let callback = \[base](value: Int) => base + value
    let result = callback(2)
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parser::parse(&tokens, &mut sink);
    let program = resolver::resolve(program, &mut sink);
    let module = typeck::typecheck(program, &mut sink);
    assert!(!sink.has_errors(), "diagnostics: {:#?}", sink.diagnostics());
    let nir = compiler::nir::lowering::lower(module);
    let closure = nir
        .functions
        .iter()
        .find(|function| function.name.starts_with("__closure_"))
        .expect("closure lowering should synthesize a function");
    assert_eq!(
        closure
            .sig
            .params
            .iter()
            .map(|param| param.inner.clone())
            .collect::<Vec<_>>(),
        vec![
            compiler::hir::types::Ty::Pointer(Box::new(compiler::hir::types::Ty::Unit), false),
            compiler::hir::types::Ty::Int,
        ]
    );

    let mut vm = compiler::nir::vm::Vm::new(nir.clone());
    assert!(matches!(
        vm.run().expect("execute captured closure in VM"),
        compiler::nir::vm::VmValue::Unit
    ));
    backends::compile(BackendKind::Cranelift, &nir, &BackendOptions::default())
        .expect("Cranelift should lower captured closure creation and calls");
    let llvm_ir = backends::llvm::emit_llvm_ir(&nir, &BackendOptions::default())
        .expect("LLVM should lower captured closure creation and calls");
    assert!(llvm_ir.contains("noctivue_rt_closure_new"));
}

#[test]
fn non_capturing_closure_lowers_to_native_function_pointer() {
    compile_source_to_object(
        "non_capturing_closure",
        "main():\n    let callback = \\[](value: Int) => value + 1\n    let result = callback(41)\n",
        &BackendOptions::default(),
    );
}

#[test]
fn int_division_and_int_return() {
    // Exercises: checked_sdiv (NOT a bare sdiv — see lower.rs's Div arm),
    // Sub, and a non-Unit main (I64 Cranelift return).
    compile_source_to_object(
        "div",
        "fn main() -> Int:\n    let q = 100 / 4\n    q - 25\n",
        &BackendOptions::default(),
    );
}

#[test]
fn narrow_integer_phi_lowers_to_cranelift_object() {
    compile_source_to_object(
        "narrow-integer-phi",
        "fn role_code(enabled: Bool) -> Int32:\n    if enabled:\n        1\n    else:\n        0\n\nmain():\n    let role = role_code(true)\n",
        &BackendOptions::default(),
    );
}

#[test]
fn nullary_enum_constructors_keep_their_declared_type() {
    compile_source_to_object(
        "nullary-enum",
        "enum Easing:\n    Linear()\n    EaseIn()\n\nfn linear() -> Easing:\n    Linear()\n\nmain():\n    let easing = linear()\n",
        &BackendOptions::default(),
    );
}

#[test]
fn qualified_nullary_state_constructors_keep_their_owner() {
    compile_source_to_object(
        "qualified-nullary-state",
        "state First:\n    Only\n\nstate Second:\n    Other\n    Only\n\nderive first() -> First:\n    First.Only()\n\nderive second() -> Second:\n    Second.Only()\n\nmain():\n    let first_value = first()\n    let second_value = second()\n",
        &BackendOptions::default(),
    );
}

#[test]
fn sizeof_and_alignof_lower_to_native_code() {
    compile_source_to_object(
        "layout-intrinsics",
        "fn main() -> Int:\n    sizeof(1) + alignof(1)\n",
        &BackendOptions::default(),
    );
}

#[test]
fn sizeof_and_alignof_execute_in_nir_vm() {
    let source = "fn main() -> Int:\n    sizeof(1) * 10 + alignof(1)\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parser::parse(&tokens, &mut sink);
    let program = resolver::resolve(program, &mut sink);
    let module = typeck::typecheck(program, &mut sink);
    assert!(!sink.has_errors(), "diagnostics: {:#?}", sink.diagnostics());
    let mut vm = compiler::nir::vm::Vm::new(compiler::nir::lowering::lower(module));
    assert!(matches!(
        vm.run().expect("execute layout intrinsic"),
        compiler::nir::vm::VmValue::Int(88)
    ));
}

#[test]
fn null_pointer_comparisons_compile_and_execute_in_nir_vm() {
    let source = "fn is_null(value: *mut Int) -> Bool:\n    value == null\n\nfn main() -> Int:\n    if is_null(null): 0 else: 1\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parser::parse(&tokens, &mut sink);
    let program = resolver::resolve(program, &mut sink);
    let module = typeck::typecheck(program, &mut sink);
    assert!(!sink.has_errors(), "diagnostics: {:#?}", sink.diagnostics());
    let mut vm = compiler::nir::vm::Vm::new(compiler::nir::lowering::lower(module));
    assert!(matches!(
        vm.run().expect("execute null pointer comparison"),
        compiler::nir::vm::VmValue::Int(0)
    ));
}

#[test]
fn mutable_reference_capture_aliases_its_source() {
    let source = r#"fn increment(counter: &mut Int) -> Int:
    *counter = *counter + 1
    *counter

fn main() -> Int:
    var count = 1
    let callback = \[&mut count]() => increment(count)
    callback()
"#;
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parser::parse(&tokens, &mut sink);
    let program = resolver::resolve(program, &mut sink);
    let module = typeck::typecheck(program, &mut sink);
    assert!(!sink.has_errors(), "diagnostics: {:#?}", sink.diagnostics());
    let mut vm = compiler::nir::vm::Vm::new(compiler::nir::lowering::lower(module));
    let result = vm.run().expect("execute mutable reference capture");
    assert!(
        matches!(&result, compiler::nir::vm::VmValue::Int(2)),
        "expected the closure to update its source, got {result:?}"
    );
}

#[test]
fn null_pointer_comparison_lowers_to_native_code() {
    compile_source_to_object(
        "null-pointer",
        "fn is_null(value: *const Int) -> Bool:\n    value == null\n\nmain():\n    let result = is_null(null)\n",
        &BackendOptions::default(),
    );
}

#[test]
fn c_callback_function_pointer_lowers_to_cranelift_object() {
    compile_source_to_object(
        "c-callback",
        "ffi:\n    derive increment(value: Int) -> Int:\n        value + 1\n\nshift main():\n    let callback: extern \"C\" fn(Int) -> Int = increment\n    let answer = callback(41)\n",
        &BackendOptions::default(),
    );
}

#[test]
fn unicode_string_index_lowers_to_cranelift_object() {
    compile_source_to_object(
        "unicode-string-index",
        "fn char_at(value: String, index: Int) -> Char:\n    value[index]\n\nmain():\n    let selected = char_at(\"Aé🙂\", 2)\n",
        &BackendOptions::default(),
    );
}

#[test]
fn nested_short_circuit_lowers_to_cranelift_object() {
    compile_source_to_object(
        "nested-short-circuit",
        "fn and_or(a: Bool, b: Bool, c: Bool) -> Bool:\n    a && (b || c)\n\nfn or_and(a: Bool, b: Bool, c: Bool) -> Bool:\n    a || (b && c)\n\nmain():\n    let one = and_or(true, false, true)\n    let two = or_and(false, true, true)\n",
        &BackendOptions::default(),
    );
}

#[test]
fn repr_c_struct_pointer_fields_lower_to_cranelift_object() {
    compile_source_to_object(
        "repr-c-struct",
        "#[repr(C)]\nstruct PointerPair:\n    tag: Int32\n    value: Ptr<Char>\n\nfn make_pair(tag: Int32, value: Ptr<Char>) -> PointerPair:\n    PointerPair { tag: tag, value: value }\n\nmain():\n    return\n",
        &BackendOptions::default(),
    );
}

#[test]
fn cranelift_target_capability_is_explicit_and_auto_falls_back_to_llvm() {
    let source = "main():\n    return\n";
    let mut sink = DiagnosticSink::new();
    let tokens = lexer::lex(source, &mut sink);
    let program = parser::parse(&tokens, &mut sink);
    let program = resolver::resolve(program, &mut sink);
    let module = typeck::typecheck(program, &mut sink);
    assert!(!sink.has_errors(), "fixture failed to typecheck");
    let module = compiler::nir::lowering::lower(module);
    let options = BackendOptions {
        target: TargetSpec::Triple("i686-unknown-linux-gnu".to_string()),
        ..BackendOptions::default()
    };

    if let Some(issue) =
        compiler::backends::cranelift::driver::target_support_issue(&module, &options)
    {
        let error = backends::compile(BackendKind::Cranelift, &module, &options)
            .expect_err("explicit Cranelift request must report unsupported targets");
        assert!(
            error.message.contains(&issue),
            "expected target capability reason `{issue}`, got `{}`",
            error.message
        );
        if compiler::backends::llvm::clang_available() {
            let plan =
                compiler::backends::planner::plan_backend(BackendKind::Auto, &module, &options)
                    .expect("Auto should select the compatible LLVM backend");
            assert_eq!(plan.backend, BackendKind::Llvm);
        }
    } else {
        backends::compile(BackendKind::Cranelift, &module, &options)
            .expect("supported Cranelift target should compile");
    }
}

#[test]
fn backend_options_configure_cranelift() {
    let options = BackendOptions {
        target: TargetSpec::Host,
        optimization: OptimizationLevel::SpeedAndSize,
        intent: CompilationIntent::Development,
    };
    compile_source_to_object("optimized", "fn main() -> Int:\n    42\n", &options);
}

#[test]
fn cranelift_emits_native_objects_for_x64_windows_and_linux() {
    let source = "ffi:\n    derive noctivue_add(a: Int, b: Int) -> Int:\n        a + b\nshift main():\n    let answer = noctivue_add(40, 2)\n";
    for (name, triple) in [
        ("cross_windows", "x86_64-pc-windows-msvc"),
        ("cross_x64_linux", "x86_64-unknown-linux-gnu"),
    ] {
        let options = BackendOptions {
            target: TargetSpec::Triple(triple.to_string()),
            optimization: OptimizationLevel::Default,
            intent: CompilationIntent::Development,
        };
        let object = compile_source_to_object(name, source, &options);
        assert!(object.exists(), "Cranelift did not emit {triple} object");
    }
}

#[test]
fn cranelift_uses_target_pointer_width_for_c_abi_signatures() {
    let source = "ffi:\n    derive noctivue_ptr(value: Ptr<Char>) -> Ptr<Char>:\n        value\nshift main():\n    return\n";
    let options = BackendOptions {
        target: TargetSpec::Triple("x86_64-unknown-linux-gnu".to_string()),
        ..BackendOptions::default()
    };
    let object = compile_source_to_object("pointer_x64", source, &options);
    assert!(object.exists(), "Cranelift did not emit pointer object");
}

#[test]
fn noctivue_profile_emits_only_supported_runtime_imports() {
    let nir = lower_test_source("noctivue-profile", "main():\n    print(\"ready\")\n");
    let options = BackendOptions {
        target: TargetSpec::Triple("x86_64-pc-windows-msvc".to_string()),
        ..BackendOptions::default()
    };
    let bytes =
        compiler::backends::cranelift::driver::compile_to_noctivue_object_bytes(&nir, &options)
            .expect("Noctivue-native profile should compile the supported print program");
    let file = object::File::parse(bytes.as_slice()).expect("parse emitted COFF object");
    let runtime_imports = file
        .symbols()
        .filter(|symbol| symbol.is_undefined())
        .filter_map(|symbol| symbol.name().ok())
        .filter(|name| name.starts_with("noctivue_rt_") || name.starts_with("noctivue_dashboard_"))
        .collect::<std::collections::BTreeSet<_>>();
    let supported = compiler::backends::cranelift::abi::NOCTIVUE_RUNTIME_IMPORTS
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();

    assert!(
        runtime_imports.contains("noctivue_rt_print"),
        "expected the object to import print, found {runtime_imports:?}"
    );
    assert!(
        runtime_imports.iter().all(|name| supported.contains(name)),
        "object contains runtime imports not provided by the Noctivue runtime: {runtime_imports:?}"
    );
}

#[test]
fn noctivue_profile_accepts_closures() {
    let source = r#"
main():
    let base = 40
    let callback = \[base](value: Int) => base + value
    let result = callback(2)
"#;
    let nir = lower_test_source("noctivue-closure", source);
    let options = BackendOptions {
        target: TargetSpec::Triple("x86_64-pc-windows-msvc".to_string()),
        ..BackendOptions::default()
    };
    let bytes =
        compiler::backends::cranelift::driver::compile_to_noctivue_object_bytes(&nir, &options)
            .expect("closures should compile in the Noctivue profile");
    let file = object::File::parse(bytes.as_slice()).expect("parse emitted COFF object");
    let names = file
        .symbols()
        .filter(|symbol| symbol.is_undefined())
        .filter_map(|symbol| symbol.name().ok())
        .collect::<std::collections::BTreeSet<_>>();
    for name in [
        "noctivue_rt_closure_new",
        "noctivue_rt_closure_retain",
        "noctivue_rt_closure_func",
        "noctivue_rt_closure_env",
        "noctivue_rt_closure_release",
    ] {
        assert!(
            names.contains(name),
            "missing closure runtime import {name}"
        );
    }

}

#[test]
fn noctivue_profile_accepts_ordered_collections() {
    let source = r#"
main():
    let map: OrderedMap[Int, Int] = ordered_map_new_builtin()
    ordered_map_insert_builtin(map, 7, 70)
    ordered_map_insert_builtin(map, 3, 30)
    ordered_map_insert_builtin(map, 7, 71)
    let length = ordered_map_len_builtin(map)
    let first_key = ordered_map_key_at_builtin(map, 0)
    let first_value = ordered_map_value_at_builtin(map, 0)
    ordered_map_remove_builtin(map, 3)
    ordered_map_release_builtin(map)
    0
"#;
    let nir = lower_test_source("noctivue-ordered-map", source);
    let options = BackendOptions {
        target: TargetSpec::Triple("x86_64-pc-windows-msvc".to_string()),
        ..BackendOptions::default()
    };
    let bytes =
        compiler::backends::cranelift::driver::compile_to_noctivue_object_bytes(&nir, &options)
            .expect("ordered collections should compile in the Noctivue profile");
    let file = object::File::parse(bytes.as_slice()).expect("parse emitted COFF object");
    let names = file
        .symbols()
        .filter(|symbol| symbol.is_undefined())
        .filter_map(|symbol| symbol.name().ok())
        .collect::<std::collections::BTreeSet<_>>();
    assert!(
        names.contains("noctivue_rt_ordered_map_op"),
        "missing ordered collection runtime import"
    );
}

#[test]
fn noctivue_profile_accepts_raw_byte_memory() {
    let nir = lower_test_source(
        "noctivue-raw-memory",
        "fn main() -> Int:\n    let data = alloc_bytes_builtin(4)\n    let resized = realloc_bytes_builtin(data, 8)\n    free_bytes_builtin(resized)\n    0\n",
    );
    let options = BackendOptions {
        target: TargetSpec::Triple("x86_64-pc-windows-msvc".to_string()),
        ..BackendOptions::default()
    };
    let bytes =
        compiler::backends::cranelift::driver::compile_to_noctivue_object_bytes(&nir, &options)
            .expect("raw byte memory should compile in the Noctivue-native profile");
    let file = object::File::parse(bytes.as_slice()).expect("parse emitted COFF object");
    let names = file
        .symbols()
        .filter(|symbol| symbol.is_undefined())
        .filter_map(|symbol| symbol.name().ok())
        .collect::<std::collections::BTreeSet<_>>();
    let observer_imports = [
        "noctivue_rt_weak_create",
        "noctivue_rt_weak_retain",
        "noctivue_rt_weak_load",
        "noctivue_rt_weak_release",
        "noctivue_rt_unowned_create",
        "noctivue_rt_unowned_retain",
        "noctivue_rt_unowned_load",
        "noctivue_rt_unowned_release",
    ];
    for name in observer_imports {
        assert!(
            compiler::backends::cranelift::abi::NOCTIVUE_RUNTIME_IMPORTS.contains(&name),
            "missing observer allowlist import {name}"
        );
    }
    for name in [
        "noctivue_rt_alloc_bytes",
        "noctivue_rt_realloc_bytes",
        "noctivue_rt_free_bytes",
    ] {
        assert!(names.contains(name), "missing raw-memory import {name}");
    }
}

#[test]
fn noctivue_profile_accepts_byte_buffers() {
    let nir = lower_test_source(
        "noctivue-byte-buffer",
        "fn main() -> Int:\n    let buffer = byte_buffer_new_builtin(1)\n    byte_buffer_append_builtin(buffer, 65)\n    byte_buffer_append_builtin(buffer, 66)\n    let snapshot = byte_buffer_snapshot_builtin(buffer)\n    let previous = byte_buffer_set_builtin(buffer, 1, 67)\n    byte_buffer_release_builtin(buffer)\n    previous\n",
    );
    let options = BackendOptions {
        target: TargetSpec::Triple("x86_64-pc-windows-msvc".to_string()),
        ..BackendOptions::default()
    };
    let bytes =
        compiler::backends::cranelift::driver::compile_to_noctivue_object_bytes(&nir, &options)
            .expect("ByteBuffer operations should compile in the Noctivue-native profile");
    let file = object::File::parse(bytes.as_slice()).expect("parse emitted COFF object");
    let names = file
        .symbols()
        .filter(|symbol| symbol.is_undefined())
        .filter_map(|symbol| symbol.name().ok())
        .collect::<std::collections::BTreeSet<_>>();
    assert!(
        names.contains("noctivue_rt_byte_buffer_op"),
        "missing ByteBuffer runtime import"
    );
}

#[test]
fn noctivue_profile_accepts_result_backed_byte_buffer_operations() {
    let source = r#"fn main() -> Int:
    let buffer = byte_buffer_new_builtin(1)
    byte_buffer_append_builtin(buffer, 65)
    byte_buffer_append_builtin(buffer, 66)
    match byte_buffer_write_u8_builtin(buffer, 255):
        Ok(new_length):
            if new_length != 3:
                print("byte write result mismatch")
        Err(_):
            print("byte write failed")
    match byte_buffer_align_builtin(buffer, 4):
        Ok(padding):
            if padding != 1:
                print("align result mismatch")
        Err(_):
            print("align failed")
    match byte_buffer_write_u16_be_builtin(buffer, 4660):
        Ok(new_length):
            if new_length != 6:
                print("write result mismatch")
        Err(_):
            print("write failed")
    match byte_buffer_patch_u16_be_builtin(buffer, 0, 22136):
        Ok(previous):
            if previous != 16706:
                print("patch result mismatch")
        Err(_):
            print("patch failed")
    match byte_buffer_patch_u8_builtin(buffer, 2, 127):
        Ok(previous):
            if previous != 255:
                print("byte patch result mismatch")
        Err(_):
            print("byte patch failed")
    match byte_buffer_write_i16_le_builtin(buffer, -2):
        Ok(new_length):
            if new_length != 8:
                print("signed write result mismatch")
        Err(_):
            print("signed write failed")
    match byte_buffer_patch_i16_le_builtin(buffer, 6, -3):
        Ok(previous):
            if previous != -2:
                print("signed patch result mismatch")
        Err(_):
            print("signed patch failed")
    match byte_buffer_write_u32_le_builtin(buffer, 305419896):
        Ok(new_length):
            if new_length != 12:
                print("wide write result mismatch")
        Err(_):
            print("wide write failed")
    match byte_buffer_patch_i32_be_builtin(buffer, 8, -1):
        Ok(previous):
            if previous != 2018915346:
                print("wide patch result mismatch")
        Err(_):
            print("wide patch failed")
    match byte_buffer_write_i64_be_builtin(buffer, -2):
        Ok(new_length):
            if new_length != 20:
                print("64-bit write result mismatch")
        Err(_):
            print("64-bit write failed")
    match byte_buffer_patch_i64_le_builtin(buffer, 12, -3):
        Ok(previous):
            if previous > 9223372036854775807:
                print("64-bit patch result mismatch")
        Err(_):
            print("64-bit patch failed")
    if byte_buffer_get_builtin(buffer, 2) != 127 || byte_buffer_get_builtin(buffer, 6) != 253 || byte_buffer_get_builtin(buffer, 7) != 255:
        print("byte buffer narrow encoding mismatch")
    if byte_buffer_get_builtin(buffer, 8) != 255 || byte_buffer_get_builtin(buffer, 11) != 255 || byte_buffer_get_builtin(buffer, 12) != 253 || byte_buffer_get_builtin(buffer, 19) != 255:
        print("byte buffer wide encoding mismatch")
    match byte_buffer_slice_builtin(buffer, 0, 20):
        Ok(view):
            if byte_buffer_view_len_builtin(view) != 20 || byte_buffer_view_get_builtin(view, 0) != 86:
                print("slice result mismatch")
            byte_buffer_view_release_builtin(view)
        Err(_):
            print("slice failed")
    match byte_buffer_align_builtin(buffer, 0):
        Ok(_):
            print("invalid alignment accepted")
        Err(_):
            0
    match byte_buffer_slice_builtin(buffer, 0, 99):
        Ok(view):
            byte_buffer_view_release_builtin(view)
            print("invalid slice accepted")
        Err(_):
            0
    byte_buffer_release_builtin(buffer)
    0
"#;
    let nir = lower_test_source("noctivue-byte-buffer-results", source);
    let options = BackendOptions {
        target: TargetSpec::Triple("x86_64-pc-windows-msvc".to_string()),
        ..BackendOptions::default()
    };
    let bytes =
        compiler::backends::cranelift::driver::compile_to_noctivue_object_bytes(&nir, &options)
            .expect("Result-backed ByteBuffer operations should compile in the Noctivue profile");
    let file = object::File::parse(bytes.as_slice()).expect("parse emitted COFF object");
    let names = file
        .symbols()
        .filter(|symbol| symbol.is_undefined())
        .filter_map(|symbol| symbol.name().ok())
        .collect::<std::collections::BTreeSet<_>>();
    assert!(
        names.contains("noctivue_rt_byte_buffer_op"),
        "missing ByteBuffer runtime import"
    );
}

#[test]
fn noctivue_profile_accepts_static_and_arc_storage() {
    let nir = lower_test_source(
        "noctivue-static-arc",
        r#"static mut COUNTER: Int = 40

managed fn exercise_observers() -> Int:
    let arc = heap_alloc_builtin(COUNTER)
    let retained = arc_retain_builtin(arc)
    let loaded = arc_load_builtin(retained)
    arc_release_builtin(retained)
    arc_release_builtin(arc)
    loaded

fn main() -> Int:
    COUNTER = COUNTER + 2
    let quotient = 100 / 4
    let remainder = 100 % 3
    exercise_observers()
"#,
    );
    let options = BackendOptions {
        target: TargetSpec::Triple("x86_64-pc-windows-msvc".to_string()),
        ..BackendOptions::default()
    };
    let bytes =
        compiler::backends::cranelift::driver::compile_to_noctivue_object_bytes(&nir, &options)
            .expect("static and ARC storage should compile in the Noctivue profile");
    let file = object::File::parse(bytes.as_slice()).expect("parse emitted COFF object");
    let names = file
        .symbols()
        .filter(|symbol| symbol.is_undefined())
        .filter_map(|symbol| symbol.name().ok())
        .collect::<std::collections::BTreeSet<_>>();
    for name in [
        "noctivue_rt_static_load",
        "noctivue_rt_static_store",
        "noctivue_rt_arc_alloc",
        "noctivue_rt_arc_retain",
        "noctivue_rt_arc_load",
        "noctivue_rt_arc_release",
        "noctivue_rt_checked_sdiv",
        "noctivue_rt_checked_srem",
    ] {
        assert!(names.contains(name), "missing static/ARC import {name}");
    }
}
