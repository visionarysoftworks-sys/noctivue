# FFI.md — Foreign Function Interface

**Status:** C ABI priority Confirmed; Rust interop Deferred.

## 1. Priority Order

1. **C ABI** — first-class, needed for the vast majority of systems/
   platform interop on day one.
2. **Rust interoperability** — potential direct interop with Rust crates
   beyond the C ABI boundary; **Deferred**, revisit once native-mode
   codegen is stable (post-M2).

## 2. `unsafe` Requirement

All FFI declarations and calls **MUST** be wrapped in `unsafe`:

```nv
unsafe:
    extern "C" fn strlen(s: *const Char) -> UInt

    let len = strlen(my_c_string)
```

`unsafe` marks the boundary where the compiler's safety guarantees
(ownership/borrow checking, bounds checking) stop being enforced and the
programmer takes responsibility for upholding them.

## 3. C Type Mapping

```text
Noctivue        C
Int / Int64     int64_t
UInt / UInt64   uint64_t
Float / Float64 double
Int8/16/32      int8_t / int16_t / int32_t
UInt8/16/32     uint8_t / uint16_t / uint32_t
Float32         float
Bool            _Bool (lowered as an 8-bit ABI value)
Char            uint32_t
Ptr<T>          T* (supported on 64-bit targets)
Unit            void return
```

`Int8`/`Int16`/`Int32`, `UInt8`/`UInt16`/`UInt32`, and `Float32` preserve
their widths through HIR and are supported in C ABI signatures. Unsuffixed
integer and float types, along with `Int64`, `UInt64`, and `Float64`, use
64-bit representations. `Int128` and `UInt128` currently resolve to the
unsuffixed integer types and are not accepted as C ABI spellings.

## 4. Pointers

`*const T` and `*mut T` are raw, unowned pointers usable only within
`unsafe` blocks. They carry no ownership/lifetime tracking — crossing
into `*const`/`*mut` is exactly the point at which Noctivue's ownership
model hands off responsibility to the programmer/C convention.

## 5. Calling Conventions

`extern "C"` is the default and only calling convention specified for
v0.1. Additional conventions (`"stdcall"`, etc., for platform-specific
needs) are **Deferred** until concrete demand appears.

## 6. Ownership Boundaries

When a native-mode owned value crosses the FFI boundary (e.g., passed
by pointer to a C function that takes ownership), the transfer **MUST**
be made explicit via a boundary function that consumes the Noctivue
value and returns a raw pointer — never an implicit, silent handoff.
Symmetric "reclaim ownership from a raw pointer" functions are required
for the return path. Exact stdlib API names for these boundary
functions are Deferred to stdlib design.

## 7. Callbacks, Structs, Strings

- **Callbacks:** explicit `extern "C" fn(...) -> ...` function-pointer
  types and non-capturing C-ABI function values are supported. Capturing
  closures are **not** directly C-ABI compatible without an explicit
  trampoline (mechanism Deferred).
- **Structs:** `#[repr(C)]` is the supported annotation. Scalar and raw
  pointer fields use target-aware C alignment and offsets. Passing or
  returning structs by value across the C ABI remains unsupported; the
  native aggregate classification rules are backend- and target-specific.
- **Strings:** Noctivue `String` (UTF-8, not necessarily null-terminated)
  is not directly a C string; boundary conversion functions
  (`String` ↔ `*const Char` null-terminated) are part of the stdlib FFI
  module, not the core language.

## 8. Platform Libraries

Linking against system/platform libraries is a `noct` package-manifest
concern (TOOLCHAIN.md), not a language-level construct.

## 9. C++ Interoperability — Experimental (M6, ADR-014)

C++ has no stable, portable ABI the way C does, so "C++ interop" is a
different problem from §1–8, not a variation on it — there is no single
type-mapping table to write. **Status: Experimental; M6 Linux ASan gate
passed in hosted CI run `47547611965` on `d379557`.** This generated-source
tier is not a general C++ ABI guarantee.

### Approved v1 binding contract

Use an explicit binding description to generate a thin C-ABI wrapper and
matching Noctivue `extern "C"` declarations. The description names the
headers, concrete C++ classes/functions, and the operations to expose;
the generator does **not** parse arbitrary C++ headers, reproduce C++
name mangling, or infer unsupported signatures. The approved v1 input is
versioned JSON, generated with `noct cxx-shim <bindings.json> --out-dir
<directory>`. It writes `<library>_cxx_shim.cpp` and
`<library>_cxx_bindings.nv`; it does not compile or link the C++ library.
Headers named in the JSON are emitted as quoted includes and must be
resolvable by the C++ compiler when compiling the generated source.

The JSON has a `version` of `1`, a C-symbol-safe `library` name, one or
more `headers`, and `functions` and/or `classes`. Each function names a
qualified `cpp_name`, a `returns` type, and optional `parameters` (each
with a `name` and `ty`). Each class names a C++ `cpp_type`, optional
constructor parameters, and selected `methods`. The supported scalar
types are `bool`, `i8`/`u8`, `i16`/`u16`, `i32`/`u32`, `i64`/`u64`,
`f32`/`f64`, plus `void` returns. Templates, pointer parameters, and
aggregate values are rejected; class handles are the only generated
opaque pointers.

```json
{
  "version": 1,
  "library": "sample",
  "headers": ["record.hpp"],
  "classes": [{
    "name": "Record",
    "cpp_type": "fixture::Record",
    "constructor": [{"name": "initial", "ty": "i64"}],
    "methods": [
      {"name": "add", "returns": "void",
       "parameters": [{"name": "amount", "ty": "i64"}]},
      {"name": "value", "returns": "i64"}
    ]
  }]
}
```

Class instances cross only as opaque handles. Generated wrappers own
construction/destruction and expose selected methods using the existing
scalar and pointer C ABI; C++ object layouts and objects-by-value never
cross the boundary. Wrapper calls catch C++ exceptions so none unwind
through Noctivue or C ABI frames. Constructors return a null handle on
exception; `noct_cxx_<library>_last_error()` reports and clears the
thread-local status (`0` success, `1` caught exception, `2` null handle).
Void wrappers return an `Int32` status directly; after scalar-returning
calls, check `last_error` immediately. Destruction is deterministic and
requires a non-throwing C++ destructor. Noctivue callers remain
responsible for checking status and releasing handles.

For a package dependency, declare `tier: cxx-shim`, point
`integration.descriptor.bindings` at this JSON file, and use
`integration.build.kind: cxx-shim` with an explicit list of C++ source
inputs. `noct build` generates the wrapper and Noctivue declarations before
type checking, compiles only the generated wrapper and declared sources with
a C++17 compiler (`CXX`, or the platform default), then links them with the
native executable. It never runs a package-provided command. The standalone
`noct cxx-shim` command remains available for manual integration.

The acceptance fixture compiles a small native C++ library with a
non-trivial object, generates and compiles its wrapper, calls it through
Noctivue's existing C FFI, tests exception translation, and exercises
deterministic destruction under AddressSanitizer. This validates the
wrapper model without pretending to support automatic binding of
arbitrary C++ libraries. Linux CI always runs the ASan path. On Windows,
run `cargo test -p noct-cli --test cxx_shim` from an x64 Visual Studio
Native Tools shell with `NOCT_CXX_SHIM_ASAN=1` to opt into the local ASan
link/run check.

The current Windows worktree has also passed `cargo test -p noct-cli --test
cxx_shim` without `NOCT_CXX_SHIM_ASAN=1`; this confirms the generated-shim
round-trip on that host but is not sanitizer evidence. Hosted CI run
`47547149995` on `58db45d` reached the Linux ASan test but failed at final
linking: `-lstdc++` preceded the C++ objects and was discarded under
`--as-needed`. The test harness now emits the C++ runtime link argument after
the objects; the follow-up run `47547611965` passed the Linux ASan test.

**Explicitly out of scope for the first cut:** C++ templates/generics,
multiple inheritance, overloaded/operator APIs, and C++ objects passed
by value. Exception unwinding across the boundary is prohibited; the
generated wrapper must catch and translate exceptions. These boundaries
are revisited only if this shim approach proves viable for plain
functions and simple, concrete classes with single inheritance.

**Exit criteria (M6, IMPLEMENTATION_PLAN.md Phase 7):** a compiled C++
library with a plain-function/simple-class surface (no templates) is
called from Noctivue through a generated shim, round-tripping a
non-trivial object without a memory-safety violation under AddressSanitizer.
The test also verifies exception/status handling and deterministic
destruction. The generated-shim implementation is in place; the gate
passed in hosted CI run `47547611965` on `d379557`. The bounded tier remains
Experimental and does not add general C++ ABI compatibility to the core
language.

## 10. Native C ABI Exports

A definition declared `extern "C" export fn` is emitted by native backends
as an externally visible C-callable symbol using the platform C calling
convention. This is separate from ordinary `export fn` module visibility and
from importing a foreign function with `extern "C" fn`.
Exported functions may use the scalar and pointer types in §3; Noctivue
strings, aggregates, generic wrappers, and managed-mode values are not
exported by value. `main` remains the program entry point and is not an
exportable library symbol.

`noct build --emit-object[=<path>]` emits an object without linking the
Noctivue runtime. `--target <triple>` may be combined with this mode to
select an object target; cross-target object emission does not imply that
the host linker or runtime can link and execute that object. The initial
ABI verification covers 64-bit integer/floating values, booleans,
32-bit characters, pointers, and `Int8`/`Int16`/`Int32`,
`UInt8`/`UInt16`/`UInt32`, and `Float32`, with C calls in both directions.
Target-aware pointer widths (including 32-bit targets), aggregate layout
control, and callbacks are covered by the bounded native ABI v1 on the
verified object targets; this does not establish general 32-bit runtime
support. Aggregate-by-value C ABI signatures and cross-target final linking
are explicitly deferred from M6 and are not M6 closure gates.
