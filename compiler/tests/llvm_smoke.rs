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
    assert!(
        !sink.has_errors(),
        "LLVM smoke fixture failed to typecheck: {:?}",
        sink.diagnostics()
    );
    compiler::nir::lowering::lower(module)
}

#[test]
fn emits_scalar_calls_and_control_flow_as_llvm_ir() {
    let module = lower(
        "fn add(a: Int, b: Int) -> Int:\n    a + b\n\nmain():\n    let x = add(20, 22)\n    if x > 40:\n        print(\"{x}\")\n    else:\n        print(\"no\")\n",
    );
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit LLVM IR");

    assert!(ir.contains("define internal i64 @add(i64 %arg0, i64 %arg1)"));
    assert!(ir.contains("define i64 @noctivue_main()"));
    assert!(ir.contains("br i1"));
    assert!(ir.contains("call i64 @add"));
    assert!(ir.contains("noct_str_"));
    assert!(ir.contains("call void @noctivue_rt_print"));
}

#[test]
fn entry_returns_int_for_the_process_exit_status() {
    let module = lower("fn main() -> Int:\n    23\n");
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit LLVM IR");
    assert!(ir.contains("define i64 @noctivue_main()"));
    assert!(ir.contains("ret i64"));
}

#[test]
fn emits_raw_byte_memory_runtime_calls() {
    let module = lower(
        "fn main() -> Int:\n    let data = alloc_bytes_builtin(4)\n    let resized = realloc_bytes_builtin(data, 8)\n    free_bytes_builtin(resized)\n    0\n",
    );
    assert_eq!(compiler::backends::llvm::support_issue(&module), None);
    let ir = emit_llvm_ir(&module, &BackendOptions::default())
        .expect("emit LLVM IR for raw byte memory builtins");

    assert!(ir.contains("call i64 @noctivue_rt_alloc_bytes(i64"));
    assert!(ir.contains("call i64 @noctivue_rt_realloc_bytes(i64"));
    assert!(ir.contains("call void @noctivue_rt_free_bytes(i64"));
    assert!(ir.contains("inttoptr i64"));
    assert!(ir.contains("ptrtoint ptr"));
}

#[test]
fn emits_byte_buffer_operations_through_runtime_abi() {
    let module = lower(
        "fn main() -> Int:\n    let buffer = byte_buffer_new_builtin(1)\n    byte_buffer_append_builtin(buffer, 65)\n    byte_buffer_append_builtin(buffer, 66)\n    let count = byte_buffer_len_builtin(buffer)\n    let capacity = byte_buffer_capacity_builtin(buffer)\n    let snapshot = byte_buffer_snapshot_builtin(buffer)\n    let previous = byte_buffer_set_builtin(buffer, 1, 67)\n    let current = byte_buffer_get_builtin(buffer, 1)\n    byte_buffer_release_builtin(buffer)\n    count + capacity + snapshot[1] + previous + current\n",
    );
    assert_eq!(compiler::backends::llvm::support_issue(&module), None);
    let ir = emit_llvm_ir(&module, &BackendOptions::default())
        .expect("emit LLVM IR for ByteBuffer operations");
    assert!(ir.contains("call i64 @noctivue_rt_byte_buffer_op(i64 0"));
    assert!(ir.contains("call i64 @noctivue_rt_byte_buffer_op(i64 3"));
    assert!(ir.contains("call i64 @noctivue_rt_byte_buffer_op(i64 6"));
    assert!(ir.contains("call i64 @noctivue_rt_byte_buffer_op(i64 7"));
}

#[test]
fn emits_result_with_empty_list_payload() {
    let module = lower(
        "fn empty_items() -> Result<[Int], String>:\n    Ok([])\n\nmain():\n    let result = empty_items()\n",
    );
    let ir = emit_llvm_ir(&module, &BackendOptions::default())
        .expect("emit LLVM IR for Result with an empty list payload");

    assert!(ir.contains("define internal i64 @empty_items()"));
}

#[test]
fn emits_native_binary_io_with_list_and_result_aggregate_values() {
    let module = lower(
        "main(world: World):\n    match fs_write_bytes(world, \"fixture.bin\", [0, 127, 128, 255]):\n        Ok(_):\n            match fs_read_bytes(world, \"fixture.bin\"):\n                Ok(bytes):\n                    print(\"{bytes.length}:{bytes[0]}:{bytes[3]}\")\n                Err(e):\n                    print(\"read:{e}\")\n        Err(e):\n            print(\"write:{e}\")\n    let exists = fs_exists(world, \"fixture.bin\")\n    print(\"{exists}\")\n",
    );
    assert_eq!(compiler::backends::llvm::support_issue(&module), None);
    let ir = emit_llvm_ir(&module, &BackendOptions::default())
        .expect("emit LLVM IR for native binary file I/O");

    assert!(ir.contains("call i64 @noctivue_rt_fs_write_bytes(i64"));
    assert!(ir.contains("call i64 @noctivue_rt_fs_read_bytes(i64"));
    assert!(ir.contains("call i64 @noctivue_rt_list_get"));
    assert!(ir.contains("call i8 @noctivue_rt_fs_exists(i64"));
}

#[test]
fn deduplicates_identical_external_function_declarations() {
    let mut module = lower(
        "extern \"C\" fn external_value(value: Int) -> Int\n\nmain():\n    unsafe:\n        let value = external_value(1)\n",
    );
    let mut duplicate = module
        .functions
        .iter()
        .find(|function| function.is_extern)
        .expect("external function")
        .clone();
    duplicate.id = compiler::nir::types::FuncId(u32::MAX);
    module.functions.push(duplicate);

    let ir = emit_llvm_ir(&module, &BackendOptions::default())
        .expect("emit LLVM IR with repeated external declarations");

    assert_eq!(ir.matches("declare i64 @external_value(i64)").count(), 1);
}

#[test]
fn emits_unicode_string_index_runtime_call() {
    let module = lower(
        "fn char_at(value: String, index: Int) -> Char:\n    value[index]\n\nmain():\n    let selected = char_at(\"Aé🙂\", 2)\n",
    );
    let ir = emit_llvm_ir(&module, &BackendOptions::default())
        .expect("emit LLVM IR for Unicode string indexing");

    assert!(ir.contains("declare i32 @noctivue_rt_string_char_at(i64, i64)"));
    assert!(ir.contains("call i32 @noctivue_rt_string_char_at"));
    if clang_available() {
        let artifact = backends::compile(BackendKind::Llvm, &module, &BackendOptions::default())
            .expect("emit LLVM object for Unicode string indexing");
        assert_eq!(artifact.format, ArtifactFormat::NativeObject);
        assert!(!artifact.bytes.is_empty());
    }
}

#[test]
fn lowers_pointer_offsets_and_differences_in_pointee_elements() {
    let module = lower(
        "fn offset(pointer: Ptr<Int>, count: Int) -> Ptr<Int>:\n    pointer + count\n\nfn byte_offset(pointer: Ptr<UInt8>, count: Int) -> Ptr<UInt8>:\n    pointer + count\n\nfn distance(left: Ptr<Int>, right: Ptr<Int>) -> Int:\n    left - right\n\nmain():\n    return\n",
    );
    let offset_fn = module
        .get_function("offset")
        .expect("pointer offset function");
    assert!(offset_fn
        .blocks
        .iter()
        .flat_map(|block| &block.instrs)
        .any(|instr| matches!(instr, compiler::nir::instr::Instr::PointerOffset { .. })));
    let byte_offset_fn = module
        .get_function("byte_offset")
        .expect("byte pointer offset function");
    assert!(byte_offset_fn
        .blocks
        .iter()
        .flat_map(|block| &block.instrs)
        .any(|instr| matches!(instr, compiler::nir::instr::Instr::PointerOffset { .. })));
    let difference_fn = module
        .get_function("distance")
        .expect("pointer difference function");
    assert!(difference_fn
        .blocks
        .iter()
        .flat_map(|block| &block.instrs)
        .any(|instr| matches!(instr, compiler::nir::instr::Instr::PointerDifference { .. })));

    let ir = emit_llvm_ir(&module, &BackendOptions::default())
        .expect("emit typed pointer arithmetic in LLVM IR");
    assert!(ir.contains("getelementptr i64, ptr"));
    assert!(ir.contains("getelementptr i8, ptr"));
    assert!(ir.contains("sdiv i64"));

    let artifact = backends::compile(BackendKind::Cranelift, &module, &BackendOptions::default())
        .expect("emit typed pointer arithmetic with Cranelift");
    assert_eq!(artifact.format, ArtifactFormat::NativeObject);
}

#[test]
fn lowers_managed_arc_lifetime_operations_on_native_backends() {
    let module = lower(
        "managed fn exercise() -> String:\n    let original = heap_alloc_builtin(7)\n    let loaded = arc_load_builtin(original)\n    let original_id = arc_id_builtin(original)\n    let retained = arc_retain_builtin(original)\n    let retained_id = arc_id_builtin(retained)\n    let weak_ref = weak_create_builtin(original)\n    let upgraded = weak_load_builtin(weak_ref)\n    let unowned_ref = unowned_create_builtin(original)\n    let unowned_value = unowned_load_builtin(unowned_ref)\n    match upgraded:\n        Some(owner): arc_release_builtin(owner)\n        None: print(\"expired\")\n    arc_release_builtin(original)\n    arc_release_builtin(retained)\n    if loaded == 7 && original_id == retained_id && unowned_value == 7:\n        \"managed-lifetime-ok\"\n    else:\n        \"managed-lifetime-failed\"\n\nmain():\n    println(exercise())\n",
    );
    assert_eq!(compiler::backends::llvm::support_issue(&module), None);

    let ir = emit_llvm_ir(&module, &BackendOptions::default())
        .expect("emit LLVM IR for managed ARC operations");
    assert!(ir.contains("declare i64 @noctivue_rt_arc_alloc(i64)"));
    assert!(ir.contains("declare void @noctivue_rt_arc_retain(i64)"));
    assert!(ir.contains("declare i64 @noctivue_rt_arc_load(i64)"));
    assert!(ir.contains("declare void @noctivue_rt_arc_release(i64)"));
    assert!(ir.contains("declare i64 @noctivue_rt_weak_create(i64)"));
    assert!(ir.contains("declare i64 @noctivue_rt_weak_load(i64)"));
    assert!(ir.contains("declare i64 @noctivue_rt_unowned_create(i64)"));
    assert!(ir.contains("declare i64 @noctivue_rt_unowned_load(i64)"));
    assert!(ir.contains("call i64 @noctivue_rt_arc_alloc(i64"));
    assert!(ir.contains("call void @noctivue_rt_arc_retain(i64"));
    assert!(ir.contains("call i64 @noctivue_rt_arc_load(i64"));
    assert!(ir.contains("call void @noctivue_rt_arc_release(i64"));
    assert!(ir.contains("call i64 @noctivue_rt_weak_create(i64"));
    assert!(ir.contains("call i64 @noctivue_rt_weak_load(i64"));
    assert!(ir.contains("call i64 @noctivue_rt_unowned_create(i64"));
    assert!(ir.contains("call i64 @noctivue_rt_unowned_load(i64"));

    let artifact = backends::compile(BackendKind::Cranelift, &module, &BackendOptions::default())
        .expect("emit Cranelift object for managed ARC operations");
    assert_eq!(artifact.format, ArtifactFormat::NativeObject);
    assert!(!artifact.bytes.is_empty());
}

#[test]
fn managed_arc_load_round_trips_pointer_payloads() {
    let module = lower(
        "managed fn pointer_round_trip() -> String:\n    let pointer: *const Int = null\n    let reference = heap_alloc_builtin(pointer)\n    let loaded = arc_load_builtin(reference)\n    let same = loaded == null\n    arc_release_builtin(reference)\n    if same:\n        \"pointer-round-trip-ok\"\n    else:\n        \"pointer-round-trip-failed\"\n\nmain():\n    println(pointer_round_trip())\n",
    );
    assert_eq!(compiler::backends::llvm::support_issue(&module), None);

    let ir = emit_llvm_ir(&module, &BackendOptions::default())
        .expect("emit LLVM IR for managed pointer payload");
    assert!(ir.contains("ptrtoint ptr"));
    assert!(ir.contains("inttoptr i64"));
    assert!(ir.contains("icmp eq ptr"));

    let artifact = backends::compile(BackendKind::Cranelift, &module, &BackendOptions::default())
        .expect("emit Cranelift object for managed pointer payload");
    assert_eq!(artifact.format, ArtifactFormat::NativeObject);
    assert!(!artifact.bytes.is_empty());
}

#[test]
fn emits_null_raw_pointer_constants_as_llvm_null() {
    let module = lower(
        "fn is_null(value: *const Int) -> Bool:\n    value == null\n\nmain():\n    let result = is_null(null)\n",
    );
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit LLVM null pointer");
    assert!(ir.contains("store ptr null"));
    assert!(ir.contains("icmp eq ptr"));
}

#[test]
fn lowers_char_interpolation_on_native_backends() {
    let module = lower(
        "fn describe(value: Char) -> String:\n    \"{value}\"\n\nmain():\n    let label = describe('λ')\n",
    );
    let ir = emit_llvm_ir(&module, &BackendOptions::default())
        .expect("emit LLVM IR for Char interpolation");
    assert!(ir.contains("declare i64 @noctivue_rt_str_from_char(i32)"));
    assert!(ir.contains("call i64 @noctivue_rt_str_from_char(i32"));
    backends::compile(BackendKind::Cranelift, &module, &BackendOptions::default())
        .expect("compile Char interpolation with Cranelift");
}

#[test]
fn infers_nested_short_circuit_phi_types_after_moves_and_not() {
    let module = lower("main() -> Bool:\n    let disabled = false\n    true && !disabled\n");
    let ir = emit_llvm_ir(&module, &BackendOptions::default())
        .expect("emit LLVM IR for nested short-circuit and Not");

    assert!(ir.contains("xor i8"));
}

#[test]
fn emits_exported_c_abi_functions_with_external_linkage() {
    let module = lower(
        r#"ffi:
    derive noctivue_add(a: Int, b: Int) -> Int:
        a + b
    derive noctivue_float(value: Float) -> Float:
        value
    derive noctivue_bool(value: Bool) -> Bool:
        value
    derive noctivue_char(value: Char) -> Char:
        value
    derive noctivue_i8(value: Int8) -> Int8:
        value
    derive noctivue_i16(value: Int16) -> Int16:
        value
    derive noctivue_i32(value: Int32) -> Int32:
        value
    derive noctivue_u8(value: UInt8) -> UInt8:
        value
    derive noctivue_u16(value: UInt16) -> UInt16:
        value
    derive noctivue_u32(value: UInt32) -> UInt32:
        value
    derive noctivue_f32(value: Float32) -> Float32:
        value

shift main():
    let answer = noctivue_add(40, 2)
"#,
    );
    assert_eq!(compiler::backends::llvm::support_issue(&module), None);
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit exported LLVM IR");
    assert!(ir.contains("define i64 @noctivue_add(i64 %arg0, i64 %arg1)"));
    assert!(ir.contains("define double @noctivue_float(double %arg0)"));
    assert!(ir.contains("define i8 @noctivue_bool(i8 %arg0)"));
    assert!(ir.contains("define i32 @noctivue_char(i32 %arg0)"));
    assert!(ir.contains("define i8 @noctivue_i8(i8 %arg0)"));
    assert!(ir.contains("define i16 @noctivue_i16(i16 %arg0)"));
    assert!(ir.contains("define i32 @noctivue_i32(i32 %arg0)"));
    assert!(ir.contains("define i8 @noctivue_u8(i8 %arg0)"));
    assert!(ir.contains("define i16 @noctivue_u16(i16 %arg0)"));
    assert!(ir.contains("define i32 @noctivue_u32(i32 %arg0)"));
    assert!(ir.contains("define float @noctivue_f32(float %arg0)"));
    assert!(!ir.contains("define internal i64 @noctivue_add"));
}

#[test]
fn llvm_uses_target_pointer_type_for_c_abi_signatures() {
    let module = lower(
        "ffi:\n    derive noctivue_ptr(value: Ptr<Char>) -> Ptr<Char>:\n        value\nshift main():\n    return\n",
    );
    let options = BackendOptions {
        target: compiler::backends::TargetSpec::Triple("i686-unknown-linux-gnu".to_string()),
        ..BackendOptions::default()
    };
    let ir = emit_llvm_ir(&module, &options).expect("emit 32-bit pointer LLVM IR");
    assert!(ir.contains("target triple = \"i686-unknown-linux-gnu\""));
    assert!(ir.contains("define ptr @noctivue_ptr(ptr %arg0)"));
    if clang_available() {
        let artifact = backends::compile(BackendKind::Llvm, &module, &options)
            .expect("emit 32-bit pointer LLVM object");
        assert_eq!(artifact.target, "i686-unknown-linux-gnu");
        assert!(!artifact.bytes.is_empty());
    }
}

#[test]
fn lowers_explicit_c_callbacks_to_function_pointers_and_indirect_calls() {
    let module = lower(
        "ffi:\n    derive increment(value: Int) -> Int:\n        value + 1\n\nshift main():\n    let callback: extern \"C\" fn(Int) -> Int = increment\n    let answer = callback(41)\n",
    );
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit callback LLVM IR");
    assert!(ir.contains("store ptr @increment"));
    assert!(ir.contains("call i64 %t"));
    assert!(!ir.contains("inttoptr i64"));
    if clang_available() {
        let artifact = backends::compile(BackendKind::Llvm, &module, &BackendOptions::default())
            .expect("emit callback LLVM object");
        assert!(!artifact.bytes.is_empty());
    }
}

#[test]
fn lowers_named_function_values_to_internal_function_pointers() {
    let module = lower(
        "fn add_one(value: Int) -> Int:\n    value + 1\n\nfn apply(callback: (Int) -> Int, value: Int) -> Int:\n    callback(value)\n\nmain():\n    let answer = apply(add_one, 41)\n",
    );
    let ir = emit_llvm_ir(&module, &BackendOptions::default())
        .expect("emit named function-value LLVM IR");
    assert!(ir.contains("store ptr @add_one"));
    assert!(ir.contains("call i64 %t"));
}

#[test]
fn repr_c_struct_pointer_fields_use_target_pointer_layout() {
    let module = lower(
        "#[repr(C)]\nstruct PointerPair:\n    tag: Int32\n    value: Ptr<Char>\n\nfn make_pair(tag: Int32, value: Ptr<Char>) -> PointerPair:\n    PointerPair { tag: tag, value: value }\n\nmain():\n    return\n",
    );
    assert!(module.repr_c_structs.contains("PointerPair"));

    let options = BackendOptions {
        target: compiler::backends::TargetSpec::Triple("i686-unknown-linux-gnu".to_string()),
        ..BackendOptions::default()
    };
    let ir = emit_llvm_ir(&module, &options).expect("emit target-aware repr(C) layout");
    assert!(ir.contains("%noctivue_repr_c_PointerPair = type { i32, ptr }"));
    assert!(ir.contains("getelementptr inbounds %noctivue_repr_c_PointerPair"));
    if clang_available() {
        let artifact = backends::compile(BackendKind::Llvm, &module, &options)
            .expect("emit i686 repr(C) struct object");
        assert_eq!(artifact.target, "i686-unknown-linux-gnu");
        assert!(!artifact.bytes.is_empty());
    }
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
fn lowers_unit_statement_merges_with_unit_values() {
    let module = lower(
        "fn value() -> Int:\n    7\n\nmain():\n    if true:\n        value()\n    match true:\n        true: value()\n        false: value()\n",
    );
    backends::compile(BackendKind::Cranelift, &module, &BackendOptions::default())
        .expect("compile statement if/match merges with Cranelift");
}

#[test]
fn lowers_struct_construction_field_access_and_updates() {
    let module = lower(
        "struct Point:\n    x: Int\n    y: Int\n\nmain():\n    var point = Point { x: 1, y: 2 }\n    point.x = 40\n    print(\"{point.x + point.y}\")\n",
    );
    assert_eq!(compiler::backends::llvm::support_issue(&module), None);
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit struct LLVM IR");
    assert!(ir.contains("call i64 @noctivue_rt_alloc(i64 16)"));
    assert!(ir.contains("inttoptr i64"));
    assert!(ir.contains("getelementptr inbounds i8"));
    assert!(ir.contains("store i64"));
    assert!(ir.contains("load i64"));
}

#[test]
fn lowers_tuple_list_indexing_and_lengths() {
    let module = lower(
        "main():\n    let pair = (40, 2)\n    let values = [pair[0], pair[1]]\n    let text = \"hi\"\n    print(\"{pair[0] + pair[1] + values.length + values[1] + text.length}\")\n    let floats = [1.5, 2.5]\n    if floats[0] < floats[1]:\n        print(\"float\")\n    let chars = ['a', 'b']\n    if chars[0] == 'a':\n        print(\"char\")\n",
    );
    assert_eq!(compiler::backends::llvm::support_issue(&module), None);
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit aggregate LLVM IR");
    assert!(ir.contains("call i64 @noctivue_rt_alloc"));
    assert!(ir.contains("call i64 @noctivue_rt_list_get"));
    assert!(ir.contains("getelementptr inbounds i8"));
    assert!(ir.contains("load i64"));
    assert!(ir.contains("bitcast double"));
    assert!(ir.contains("zext i32"));
    assert!(ir.contains("trunc i64"));
}

#[test]
fn lowers_list_append_to_checked_runtime_helper() {
    let module = lower(
        "main():\n    let source = [10, 20]\n    let extended = list_append_builtin(source, 30)\n    let answer = extended[2]\n",
    );
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit list append IR");
    assert!(ir.contains("declare i64 @noctivue_rt_list_append(i64, i64)"));
    assert!(ir.contains("call i64 @noctivue_rt_list_append"));
}

#[test]
fn lowers_ordered_map_with_custom_ord_key_to_llvm() {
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
    let module = lower(source);
    assert_eq!(compiler::backends::llvm::support_issue(&module), None);
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit ordered-map LLVM IR");
    assert!(ir.contains("declare i64 @noctivue_rt_ordered_map_op"));
    assert!(ir.contains("call i64 @noctivue_rt_ordered_map_op"));
    assert!(ir.contains("ptrtoint (ptr @"));
    assert!(ir.contains("define internal i64 @__noct_trait_method_0_compare"));
    assert!(ir.contains("ptrtoint (ptr @__noct_trait_method_0_compare to i64)"));

    if clang_available() {
        let artifact = backends::compile(BackendKind::Llvm, &module, &BackendOptions::default())
            .expect("compile ordered-map LLVM object");
        assert_eq!(artifact.format, ArtifactFormat::NativeObject);
        assert!(!artifact.bytes.is_empty());
    } else {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install Clang to validate LLVM ordered-map object emission"
        );
    }
}

#[test]
fn lowers_ordered_set_to_llvm() {
    let module = lower(
        "main() -> Int:\n    let set: OrderedSet[Int] = ordered_set_new_builtin()\n    ordered_set_insert_builtin(set, 7)\n    ordered_set_contains_builtin(set, 7)\n    ordered_set_release_builtin(set)\n    0\n",
    );
    assert_eq!(compiler::backends::llvm::support_issue(&module), None);
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit ordered-set LLVM IR");
    assert!(ir.contains("declare i64 @noctivue_rt_ordered_map_op"));
    assert!(ir.contains("call i64 @noctivue_rt_ordered_map_op"));
}

#[test]
fn lowers_enums_options_and_results() {
    let module = lower(
        "enum Shape:\n    Rectangle(Float, Int)\n    Empty\n\nfn rectangle() -> Shape:\n    Rectangle(2.5, 4)\n\nfn good() -> Result<Float, String>:\n    Ok(2.5)\n\nfn bad() -> Result<Float, String>:\n    Err(\"bad\")\n\nmain():\n    let shape = rectangle()\n    match shape:\n        Rectangle(radius, count): print(\"{radius}{count}\")\n        Empty: print(\"empty\")\n    let present = Some(1.5) ?? 0.5\n    let absent = None ?? 3.5\n    print(\"{present}{absent}\")\n    let good_result = good()\n    let bad_result = bad()\n    match good_result:\n        Ok(value): print(\"{value}\")\n        Err(message): print(message)\n    match bad_result:\n        Ok(value): print(\"{value}\")\n        Err(message): print(message)\n",
    );
    assert_eq!(compiler::backends::llvm::support_issue(&module), None);
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit enum LLVM IR");
    assert!(ir.contains("call i64 @noctivue_rt_alloc"));
    assert!(ir.contains("icmp eq i64"));
    assert!(ir.contains("call void @llvm.trap()"));
    assert!(ir.contains("ret i64"));
}

#[test]
fn lowers_question_mark_propagation() {
    let module = lower(
        "fn parse() -> Result<Int, String>:\n    Err(\"bad\")\n\nfn forward() -> Result<Int, String>:\n    let value = parse()?\n    Ok(value)\n\nfn maybe() -> Option<Int>:\n    None\n\nfn forward_option() -> Option<Int>:\n    let value = maybe()?\n    Some(value)\n\nmain():\n    let result = forward()\n    let optional = forward_option()\n",
    );
    assert_eq!(compiler::backends::llvm::support_issue(&module), None);
    let forward = module
        .functions
        .iter()
        .find(|function| function.name == "forward")
        .expect("forward function");
    let payload_ty = forward
        .blocks
        .iter()
        .flat_map(|block| &block.instrs)
        .find_map(|instr| match instr {
            compiler::nir::instr::Instr::EnumPayload { ty, .. } => Some(&ty.inner),
            _ => None,
        });
    assert_eq!(payload_ty, Some(&compiler::hir::types::Ty::String));
    let ir = emit_llvm_ir(&module, &BackendOptions::default()).expect("emit EarlyReturn LLVM IR");
    assert!(ir.contains("ret i64"));
}

#[test]
fn emits_sizeof_and_alignof_as_llvm_constants() {
    let module = lower("main() -> Int:\n    sizeof(1) + alignof(1)\n");
    let ir =
        emit_llvm_ir(&module, &BackendOptions::default()).expect("emit LLVM layout intrinsics");
    assert!(ir.contains("store i64 8"));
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

#[test]
fn llvm_emits_cross_target_objects_for_x64_windows_and_aarch64_linux() {
    if !clang_available() {
        assert!(
            std::env::var_os("CI").is_none(),
            "CI must install Clang to validate cross-target LLVM object emission"
        );
        eprintln!("skipping LLVM cross-target smoke: clang is not installed");
        return;
    }

    let module = lower(
        "ffi:\n    derive noctivue_add(a: Int, b: Int) -> Int:\n        a + b\nshift main():\n    let answer = noctivue_add(40, 2)\n",
    );
    for triple in ["x86_64-pc-windows-msvc", "aarch64-unknown-linux-gnu"] {
        let options = BackendOptions {
            target: compiler::backends::TargetSpec::Triple(triple.to_string()),
            ..BackendOptions::default()
        };
        let artifact =
            backends::compile(BackendKind::Llvm, &module, &options).expect("emit target object");
        assert_eq!(artifact.target, triple);
        assert!(!artifact.bytes.is_empty());
    }
}
