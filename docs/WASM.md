# WebAssembly Backend

The WASM backend emits a WebAssembly core module from NIR. It is a bounded
compute/runtime-host slice, not a WASI executable or a browser UI runtime.

## Building

```text
noct build app.nv --emit-wasm
noct build app.nv --emit-wasm=dist/app.wasm
noct build app.nv --backend wasm --emit-wasm --target wasm32-unknown-unknown
```

`--emit-wasm` selects the WASM backend when the backend is otherwise `auto`.
The default output is beside the entry source with a `.wasm` extension. Only
`wasm32-*` target triples are accepted; the default is
`wasm32-unknown-unknown`. The output is a module artifact, not a linked
executable. The module exports `main`, source functions declared
`extern "C" export`, linear memory as `memory`, and the immutable `__heap_base`
global.

## Supported slice

Native-mode functions support numeric scalar signatures (`Int*`, `UInt*`,
`Float32`, `Float`, `Bool`, and `Char`), plus strings and aggregate values
lowered as linear-memory handles. Implemented operations include numeric
constants and arithmetic, comparisons, direct calls, branches, switches,
returns, leading Phi nodes, string concatenation/conversion/printing,
structs, tuples, lists, enum tags/payloads, `Option`, and `Result`.

The backend rejects unsupported operations and types rather than silently
substituting host or native behavior. Notable limitations include managed-mode
instructions, ARC and tasks, native pointers/function pointers, closures,
indirect calls, explicit load/store/stack-allocation operations, string
indexing and equality, and printing aggregate values. List indexing traps on
out-of-range access. The backend does not provide WASI, filesystem/network
services, allocation reclamation, or a general UI runtime.

## Host ABI and linear memory

The module defines and exports its own linear memory. Static data starts at
address 16, leaving the low addresses reserved; string literals are stored as
UTF-8 bytes and descriptors in a data segment. `__heap_base` is an immutable
address aligned to 8 bytes immediately after static data. Runtime imports
needed by the generated module are imported only when used.

The host provides `noctivue:memory.alloc(size: i32, alignment: i32) -> i32`
for dynamically created aggregates. It must return a suitably aligned,
non-overlapping range at or above `__heap_base`, growing the exported memory
when necessary. The current ABI has no free operation; allocations live for
the instance's lifetime. The host's string helpers must use the same allocator
and memory instance.

Strings are represented by an `i32` pointer to an 8-byte descriptor:

| Offset | Field |
|---|---|
| 0 | UTF-8 data pointer (`u32`) |
| 4 | UTF-8 byte length (`u32`) |

String data is not NUL-terminated. String length is measured in bytes;
source-level string indexing is not yet implemented because it indexes Unicode
scalars. String literals use static descriptors; concatenation and scalar
conversions call host functions and return descriptors in this same format.

Aggregates are `i32` pointers into the module's memory. Scalar and handle
values occupy fixed 8-byte slots in little-endian form:

| Value | Layout |
|---|---|
| Struct | One slot per declared field, in declaration order |
| Tuple | One slot per item, in tuple order |
| List | `u32` element count, 4 bytes padding, then one slot per element |
| Enum / `Option` / `Result` | `u32` tag, `u32` payload count, then payload slots |

`Option` uses tag 0 for `None` and tag 1 for `Some`; `Result` uses tag 0 for
`Ok` and tag 1 for `Err`. Named enum tags follow the variant order in the NIR
layout. These layouts are a Noctivue host ABI, not a general WASM component or
WIT ABI.

### Imports

External Noctivue functions are imported from `noctivue.host` by source
function name. Their signatures are limited to supported scalar values and
linear-memory handles; the backend does not infer a third-party module name.
Host imports below are added on demand:

| Module | Import | Signature | Purpose |
|---|---|---|---|
| `noctivue:memory` | `alloc` | `(i32, i32) -> i32` | Allocate aggregate storage |
| `noctivue:string` | `concat_utf8` | `(i32, i32) -> i32` | Concatenate string descriptors |
| `noctivue:string` | `from_i64` | `(i64, i32) -> i32` | Convert integer; second argument is signedness |
| `noctivue:string` | `from_f64` | `(f64) -> i32` | Convert float |
| `noctivue:string` | `from_bool` | `(i32) -> i32` | Convert boolean |
| `noctivue:string` | `from_char` | `(i32) -> i32` | Convert Unicode scalar |
| `noctivue:io` | `write_utf8` | `(i32, i32, i32) -> ()` | Write data pointer, byte length, newline flag |
| `noctivue:io` | `write_i64` | `(i64, i32, i32) -> ()` | Write value, signedness, newline flag |
| `noctivue:io` | `write_f64` | `(f64, i32) -> ()` | Write value and newline flag |
| `noctivue:io` | `write_bool` | `(i32, i32) -> ()` | Write value and newline flag |
| `noctivue:io` | `write_char` | `(i32, i32) -> ()` | Write scalar and newline flag |

The host is responsible for implementing these functions consistently with
the layouts above, including UTF-8 encoding, scalar formatting, memory growth,
and output behavior. This ABI is currently exercised by the Node test harness;
it is not yet a stabilized cross-runtime contract.

## Tests and browser demo

Compiler smoke tests validate module structure and unsupported-feature
diagnostics. CLI integration tests execute emitted modules in Node and compare
supported fixture output with both the interpreter and NIR VM, including
float/bool/char conversions, UTF-8 concatenation and printing, representative
aggregates, host-function imports, and allocator-driven memory growth. These
tests validate the documented imports and layouts in the Node harness; they do
not yet establish behavior across independent hosts or cover every interaction
between imports, strings, and aggregates. Node is a test/runtime host
dependency; the compiler itself uses `wasm-encoder`.
Hosted CI run `47547611965` on `d379557` passed the compiler smoke tests,
Node build/parity suite, and browser smoke test. The browser test exercises
the scalar-export DOM adapter, not `libs/ui`.

`examples/wasm_ui_demo` builds a dashboard module from numeric scalar exports
and loads it in Chromium. A small JavaScript adapter turns those values into
DOM text and the browser test verifies the rendered metrics and health status.
This demonstrates that emitted WASM runs in a browser; it does **not** compile
`libs/ui`, provide a Noctivue DOM renderer, or exercise the host ABI.
The host ABI remains provisional core-WASM plumbing and is separate from the
WIT-typed WASM-component integration planned for M7; no WIT bindings or
component linker are implemented yet.

Run the browser test after installing the demo's pinned npm dependency and
Playwright Chromium:

```text
npm ci --prefix examples/wasm_ui_demo
npm exec --prefix examples/wasm_ui_demo -- playwright install chromium
cargo test -p noct-cli --test wasm_browser_demo -- --ignored
```
