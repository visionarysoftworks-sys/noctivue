use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

#[test]
fn cli_emits_and_executes_wasm_with_loop_and_exported_function() {
    let node_available = Command::new("node")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    assert!(
        node_available,
        "CI and local WASM execution tests require Node.js"
    );

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("noctivue-wasm-build-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create test directory");
    let source = dir.join("main.nv");
    let wasm = dir.join("main.wasm");
    std::fs::write(
        &source,
        "fn sum(limit: Int) -> Int:\n    var index = 0\n    var total = 0\n    while index < limit:\n        total = total + index\n        index = index + 1\n    total\n\nextern \"C\" export fn answer() -> Int:\n    sum(5)\n\nextern \"C\" export fn negate(value: Int) -> Int:\n    -value\n\nextern \"C\" export fn add_i8(value: Int8) -> Int8:\n    value + 1\n\nextern \"C\" export fn add_u8(value: UInt8) -> UInt8:\n    value + 1\n\nextern \"C\" export fn is_negative_i8(value: Int8) -> Bool:\n    value < 0\n\nextern \"C\" export fn is_zero_u8(value: UInt8) -> Bool:\n    value == 0\n\nextern \"C\" export fn echo_bool(value: Bool) -> Bool:\n    value\n\nextern \"C\" export fn add_f32(value: Float32) -> Float32:\n    value + 0.25\n\nextern \"C\" export fn bitwise(value: Int) -> Int:\n    ((value & 7) | (value ^ 3)) + (1 << 3) + ((-16) >> 2) + (~0)\n\nextern \"C\" export fn shift_signed(value: Int8) -> Int8:\n    value >> 2\n\nextern \"C\" export fn shift_unsigned(value: UInt8) -> UInt8:\n    value >> 1\n\nextern \"C\" export fn bit_not(value: Int8) -> Int8:\n    ~value\n\nmain():\n    return\n",
    )
    .expect("write fixture");

    let build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg(format!("--emit-wasm={}", wasm.display()))
        .output()
        .expect("run noct wasm build");
    assert!(
        build.status.success(),
        "WASM build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let runner = r#"
const fs = require("fs");
WebAssembly.instantiate(fs.readFileSync(process.argv[1]))
  .then(({ instance }) => {
    const actual = instance.exports.answer();
    console.log(actual);
    if (actual !== 10n
        || instance.exports.negate(5n) !== -5n
        || instance.exports.add_i8(127) !== -128
        || instance.exports.add_u8(255) !== 0
        || instance.exports.is_negative_i8(255) !== 1
        || instance.exports.is_zero_u8(256) !== 1
        || instance.exports.echo_bool(2) !== 1
        || instance.exports.add_f32(3.5) !== 3.75
        || instance.exports.bitwise(13n) !== 18n
        || instance.exports.shift_signed(-16) !== -4
        || instance.exports.shift_unsigned(255) !== 127
        || instance.exports.bit_not(0) !== -1) {
      process.exitCode = 1;
    }
  })
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
"#;
    let run = Command::new("node")
        .arg("-e")
        .arg(runner)
        .arg(&wasm)
        .output()
        .expect("run WASM module in Node");
    assert!(
        run.status.success(),
        "WASM execution failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr),
    );
    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn wasm_rejects_unicode_scalar_string_indexing_loudly() {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("noctivue-wasm-rejection-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create test directory");
    let source = dir.join("unicode-index.nv");
    let wasm = dir.join("unicode-index.wasm");
    std::fs::write(
        &source,
        "main():\n    let text = \"Aé🙂\"\n    let selected = text[2]\n",
    )
    .expect("write Unicode string-index fixture");

    let build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg(format!("--emit-wasm={}", wasm.display()))
        .output()
        .expect("run noct WASM rejection build");

    assert_eq!(
        build.status.code(),
        Some(1),
        "WASM build accepted Unicode scalar string indexing"
    );
    assert!(
        String::from_utf8_lossy(&build.stderr)
            .contains("WASM string indexing is not supported"),
        "WASM build returned an unexpected rejection:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert!(!wasm.exists(), "rejected WASM build left an artifact behind");
    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn wasm_execution_matches_interpreter_and_vm_for_supported_values() {
    let node_available = Command::new("node")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    assert!(node_available, "WASM parity tests require Node.js");

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("noctivue-wasm-parity-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create test directory");
    let source = dir.join("parity.nv");
    let wasm = dir.join("parity.wasm");
    std::fs::write(
        &source,
        "struct Point:\n    x: Int\n    y: Int\n\nenum Message:\n    Count(Int)\n    Empty\n\nfn sum(limit: Int) -> Int:\n    var index = 0\n    var total = 0\n    while index < limit:\n        total = total + index\n        index = index + 1\n    total\n\nmain():\n    print(\"{sum(5)}\\n\")\n    print(\"WASM \" + \"parity\\n\")\n    print(\"π🙂\\n\")\n    print(\"π\" + \"🙂\\n\")\n    print(\"{1.25}|{true}|{'π'}\\n\")\n    var point = Point { x: 1, y: 2 }\n    point.x = 40\n    print(\"{point.x + point.y}\\n\")\n    let values = [10, 20, 12]\n    print(\"{values.length}\\n\")\n    print(\"{values[1]}\\n\")\n    let pair = (40, 2)\n    print(\"{pair[0] + pair[1]}\\n\")\n    let message = Count(42)\n    match message:\n        Count(value): print(\"{value}\\n\")\n        Empty: print(\"0\\n\")\n    let present: Option<Int> = Some(7)\n    match present:\n        Some(value): print(\"{value}\\n\")\n        None: print(\"none\\n\")\n    let absent: Option<Int> = None\n    match absent:\n        Some(value): print(\"{value}\\n\")\n        None: print(\"none\\n\")\n    let result: Result<Int, String> = Err(\"bad\")\n    match result:\n        Ok(value): print(\"{value}\\n\")\n        Err(message): print(\"{message}\\n\")\n",
    )
    .expect("write parity fixture");

    let run = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("run")
        .arg(&source)
        .output()
        .expect("run interpreter");
    let run_vm = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("run-vm")
        .arg(&source)
        .output()
        .expect("run NIR VM");
    let build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg(format!("--emit-wasm={}", wasm.display()))
        .output()
        .expect("build WASM");
    assert!(
        run.status.success(),
        "interpreter failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(
        run_vm.status.success(),
        "NIR VM failed:\n{}",
        String::from_utf8_lossy(&run_vm.stderr)
    );
    assert!(
        build.status.success(),
        "WASM build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(run.stdout, run_vm.stdout, "interpreter/VM baseline differs");

    let runner = r#"
const fs = require("fs");
let instance;
let memory;
let heap = 0;
const decoder = new TextDecoder();
const encoder = new TextEncoder();
function allocate(size, alignment) {
  if (!heap) heap = instance.exports.__heap_base.value;
  heap = Math.ceil(heap / alignment) * alignment;
  const end = heap + size;
  const requiredPages = Math.ceil(end / 65536);
  const currentPages = memory.buffer.byteLength / 65536;
  if (requiredPages > currentPages) memory.grow(requiredPages - currentPages);
  const result = heap;
  heap = end;
  return result;
}
function makeString(text) {
  const bytes = encoder.encode(text);
  const data = allocate(bytes.length, 1);
  new Uint8Array(memory.buffer, data, bytes.length).set(bytes);
  const descriptor = allocate(8, 4);
  const view = new DataView(memory.buffer);
  view.setUint32(descriptor, data, true);
  view.setUint32(descriptor + 4, bytes.length, true);
  return descriptor;
}
function stringBytes(descriptor) {
  const view = new DataView(memory.buffer);
  const pointer = view.getUint32(descriptor, true);
  const length = view.getUint32(descriptor + 4, true);
  return new Uint8Array(memory.buffer, pointer, length).slice();
}
const imports = {
  "noctivue:memory": {
    alloc: allocate,
  },
  "noctivue:string": {
    from_i64(value, signed) {
      return makeString((signed ? BigInt.asIntN(64, value) : BigInt.asUintN(64, value)).toString());
    },
    from_f64(value) { return makeString(String(value)); },
    from_bool(value) { return makeString(value ? "true" : "false"); },
    from_char(value) { return makeString(String.fromCodePoint(value)); },
    concat_utf8(left, right) {
      const a = stringBytes(left);
      const b = stringBytes(right);
      const data = allocate(a.length + b.length, 1);
      new Uint8Array(memory.buffer, data, a.length).set(a);
      new Uint8Array(memory.buffer, data + a.length, b.length).set(b);
      const descriptor = allocate(8, 4);
      const view = new DataView(memory.buffer);
      view.setUint32(descriptor, data, true);
      view.setUint32(descriptor + 4, a.length + b.length, true);
      return descriptor;
    },
  },
  "noctivue:io": {
    write_utf8(pointer, length, newline) {
      process.stdout.write(decoder.decode(new Uint8Array(memory.buffer, pointer, length)));
      if (newline) process.stdout.write("\n");
    },
    write_i64(value, signed, newline) {
      const output = signed ? BigInt.asIntN(64, value) : BigInt.asUintN(64, value);
      process.stdout.write(output.toString() + (newline ? "\n" : ""));
    },
    write_f64(value, newline) {
      process.stdout.write(String(value) + (newline ? "\n" : ""));
    },
    write_bool(value, newline) {
      process.stdout.write((value ? "true" : "false") + (newline ? "\n" : ""));
    },
    write_char(value, newline) {
      process.stdout.write(String.fromCodePoint(value) + (newline ? "\n" : ""));
    },
  },
};
(async () => {
  const bytes = fs.readFileSync(process.argv[1]);
  ({ instance } = await WebAssembly.instantiate(bytes, imports));
  memory = instance.exports.memory;
  instance.exports.main();
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
"#;
    let wasm_run = Command::new("node")
        .arg("-e")
        .arg(runner)
        .arg(&wasm)
        .output()
        .expect("execute WASM parity fixture");
    assert!(
        wasm_run.status.success(),
        "WASM execution failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&wasm_run.stdout),
        String::from_utf8_lossy(&wasm_run.stderr)
    );
    assert_eq!(
        wasm_run.stdout,
        run.stdout,
        "WASM output differs from interpreter/VM; wasm stderr: {}",
        String::from_utf8_lossy(&wasm_run.stderr)
    );
    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn wasm_host_allocator_grows_memory_for_large_aggregates() {
    let node_available = Command::new("node")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    assert!(node_available, "WASM memory-growth tests require Node.js");

    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("noctivue-wasm-growth-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create test directory");
    let source = dir.join("growth.nv");
    let wasm = dir.join("growth.wasm");
    let padding = "x".repeat(65_510);
    let source_text = format!(
        "extern \"C\" export fn memory_check() -> Int:\n    let text = \"{padding}\"\n    let values = [42]\n    text.length + values[0]\n\nmain():\n    let checked = memory_check()\n    return\n"
    );
    std::fs::write(&source, source_text).expect("write memory-growth fixture");

    let interpreter = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("run")
        .arg(&source)
        .output()
        .expect("run interpreter memory-growth fixture");
    let vm = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("run-vm")
        .arg(&source)
        .output()
        .expect("run NIR VM memory-growth fixture");
    let build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg(format!("--emit-wasm={}", wasm.display()))
        .output()
        .expect("build memory-growth fixture");
    assert!(
        interpreter.status.success(),
        "interpreter failed:\n{}",
        String::from_utf8_lossy(&interpreter.stderr)
    );
    assert!(
        vm.status.success(),
        "NIR VM failed:\n{}",
        String::from_utf8_lossy(&vm.stderr)
    );
    assert!(
        build.status.success(),
        "WASM build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(
        interpreter.stdout, vm.stdout,
        "interpreter/VM baseline differs"
    );

    let runner = r#"
const fs = require("fs");
let instance;
let memory;
let heap = 0;
function allocate(size, alignment) {
  if (!heap) heap = instance.exports.__heap_base.value;
  heap = Math.ceil(heap / alignment) * alignment;
  const end = heap + size;
  const requiredPages = Math.ceil(end / 65536);
  const currentPages = memory.buffer.byteLength / 65536;
  if (requiredPages > currentPages) memory.grow(requiredPages - currentPages);
  const result = heap;
  heap = end;
  return result;
}
const imports = {
  "noctivue:memory": { alloc: allocate },
};
(async () => {
  ({ instance } = await WebAssembly.instantiate(fs.readFileSync(process.argv[1]), imports));
  memory = instance.exports.memory;
  const initialSize = memory.buffer.byteLength;
  if (initialSize !== 65536) throw new Error(`expected one initial page, got ${initialSize}`);
  const value = instance.exports.memory_check();
  if (value !== 65552n) throw new Error(`unexpected aggregate result: ${value}`);
  instance.exports.main();
  if (memory.buffer.byteLength <= initialSize) throw new Error("host allocator did not grow memory");
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
"#;
    let wasm_run = Command::new("node")
        .arg("-e")
        .arg(runner)
        .arg(&wasm)
        .output()
        .expect("execute memory-growth fixture");
    assert!(
        wasm_run.status.success(),
        "WASM memory-growth execution failed:\n{}",
        String::from_utf8_lossy(&wasm_run.stderr)
    );
    assert_eq!(
        wasm_run.stdout, interpreter.stdout,
        "WASM memory-growth output differs from interpreter/VM"
    );
    std::fs::remove_dir_all(dir).expect("remove test directory");
}

#[test]
fn wasm_imports_host_functions_with_the_documented_module_name() {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir =
        std::env::temp_dir().join(format!("noctivue-wasm-import-{}-{id}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create test directory");
    let source = dir.join("host.nv");
    let wasm = dir.join("host.wasm");
    std::fs::write(
        &source,
        "extern \"C\" fn host_add(value: Int) -> Int\n\nextern \"C\" export fn answer() -> Int:\n    unsafe:\n        return host_add(37)\n\nmain():\n    return\n",
    )
    .expect("write host import fixture");
    let build = Command::new(PathBuf::from(env!("CARGO_BIN_EXE_noct")))
        .arg("build")
        .arg(&source)
        .arg(format!("--emit-wasm={}", wasm.display()))
        .output()
        .expect("build host import fixture");
    assert!(
        build.status.success(),
        "WASM build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let runner = r#"
const fs = require("fs");
WebAssembly.instantiate(fs.readFileSync(process.argv[1]), {
  "noctivue.host": { host_add: (value) => value + 5n },
})
  .then(({ instance }) => {
    if (instance.exports.answer() !== 42n) process.exitCode = 1;
  })
  .catch((error) => {
    console.error(error);
    process.exitCode = 1;
  });
"#;
    let run = Command::new("node")
        .arg("-e")
        .arg(runner)
        .arg(&wasm)
        .output()
        .expect("execute host import fixture");
    assert!(
        run.status.success(),
        "WASM execution failed:\n{}",
        String::from_utf8_lossy(&run.stderr)
    );
    std::fs::remove_dir_all(dir).expect("remove test directory");
}
