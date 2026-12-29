# Noctivue language/compiler gap implementation plan (G1–G13)

## 1. Purpose, evidence, and constraints

This plan implements the language/compiler gaps numbered G1–G13 in
`trial/RUNTIME_NATIVE_IN_NOCTIVUE.md`. It is a design and sequencing
document. It does not modify compiler, runtime, CLI, or language source.

The source of truth is the current checkout:

- `compiler/src/ast/mod.rs`
- `compiler/src/parser/grammar.rs`
- `compiler/src/typeck/mod.rs`
- `compiler/src/hir/types.rs`
- `compiler/src/hir/items.rs`
- `compiler/src/nir/instr.rs`
- `compiler/src/nir/lowering.rs`
- `compiler/src/nir/layout.rs`
- `compiler/src/backends/cranelift/driver.rs`
- `compiler/src/backends/cranelift/abi.rs`
- `compiler/src/backends/llvm.rs`
- `noct-cli/src/cmd_build.rs`
- `nestpkg/src/lib.rs`

The plan also preserves the current uncommitted work, especially the
uncommitted edits in `compiler/src/backends/llvm.rs` and
`compiler/tests/llvm_smoke.rs`. Do not overwrite or revert those changes
while implementing G1–G13. If `compiler/src/backends/llvm.rs` must be
touched, first inspect `git diff` and preserve the existing edits.

## 2. Shared architecture prerequisites

Before G1–G13 can be implemented safely, the following cross-cutting
changes are required.

1. **Generic attribute AST.**
   - Add an `Attribute` representation that preserves unknown
     attributes for targeted diagnostics.
   - Existing hard-coded parsing in `compiler/src/parser/grammar.rs`
     must be replaced, not extended ad hoc.
2. **Configuration pre-pass.**
   - Evaluate `#[cfg(...)]` and feature predicates per file, after
     parsing and before import traversal.
   - Support at least module, import, item, field, and static
     attributes.
3. **Target metadata.**
   - Add target metadata for `target_os`, `target_arch`,
     `target_family`, `pointer_width`, `endian`, and object format.
   - Expose the same metadata to compiler, backends, runtime build,
     and manifest parsing.
4. **Runtime profile plumbing.**
   - Add a `RuntimeProfile` concept separate from the existing HIR
     `Mode::{Native, Managed}`.
   - Recommended values: `Hosted` and `RuntimeFree`.
5. **Link metadata.**
   - Record DLL name, symbol name, calling convention, kind
     (`import` or `export`), section, and linkage for every extern.
6. **ABI manifest.**
   - Generate a machine-readable manifest shared by compiler, runtime,
     linker, CLI, and tests.

## 3. Sign-off decision register

The following contracts need explicit approval before coding. The
recommended defaults are listed; alternatives are shown for comparison.

| Decision | Recommended default | Alternatives | Current evidence |
|---|---|---|---|
| Runtime profile surface | CLI `--runtime-profile runtime-free\|hosted`; manifest `runtime:` metadata; CLI takes precedence; no per-item attribute | `#[no_implicit_runtime]` on a package entry module | No runtime profile exists today; G1 requires one |
| Pointer arithmetic/diff | `ptr ± Int` is element-scaled (offset by `n * sizeof(pointee)`); `ptr1 - ptr2` yields an element count; pointer arithmetic, casts, and indexing require `unsafe`; pointer↔integer casts are allowed only between pointer-width values and must round-trip exactly; reject arithmetic on zero-sized pointees | Byte-scaled arithmetic; pointer diff in bytes | Current lowering emits unscaled `Add`/`Sub` for pointer+int and pointer-pointer subtraction |
| Main/exit-code contract | Parameterless `main`; optional `-> Int` return becomes the process exit code (0–255); `Unit` means exit code 0; `main` with parameters is rejected until argv exists | Always `Unit`; explicit `exit(code)` only | Current native entry is `noctivue_main` with signature `() -> ()`; the return value is dropped by the shim |
| Attribute/cfg syntax | Preserve unknown attributes as AST; add `union`, `#[repr(...)]`, `#[cfg(...)]`, `#[feature(...)]`; cfg uses Rust-like predicates such as `target_os = "windows"` and `feature = "..."`, with `all`/`any`/`not` | `when` syntax or separate `cfg` keyword | Parser currently accepts only `#[repr(C)]` and `#[link(name = "...")]`; other attributes are rejected |
| Atomic/slice surface | Explicit intrinsics: `atomic_load`, `atomic_store`, `atomic_compare_exchange`, `atomic_thread_fence`, `volatile_load`, `volatile_store`, `memcpy`, `memset`, `memcmp`; slice type is `Slice<T>` with `slice_new`, `slice_len`, and unchecked/indexed access | Typed wrapper types or method chains | No atomics, volatile, fences, or first-class slices exist today |

Recommended pointer model (G2): `let p: *const Int = ...; let q: *const Int = p + 1; let n: Int = p - q;` then `q` is one element past `p` and `n` is `1`. `p + 1` and `p - 1` are element-scaled. `p as Int` and `Int as *const Int` require `unsafe` and an exact pointer-width match, and must round-trip. Pointer arithmetic, pointer casts, and pointer indexing require `unsafe`. Zero-sized pointee arithmetic is rejected.

Recommended main contract (G6): `main` is parameterless. `main -> Int` makes the declared return the process exit code (0–255). `main -> Unit` means exit code 0. `main` with parameters is rejected until argv exists.

## 4. Cross-cutting changes

The following changes are prerequisites for every gap:

- `compiler/src/ast/mod.rs`
  - Add attribute, union, slice, static metadata, function metadata,
    and entry metadata.
- `compiler/src/parser/grammar.rs`
  - Replace the hard-coded attribute parser.
  - Add union, cfg, feature, thread-local, layout, and entry syntax.
- `compiler/src/lexer/token.rs`
  - Add tokens for `union`, `cfg`, `feature`, `thread_local`,
    `alignas`, `packed`, and any chosen syntax.
- `compiler/src/lexer/meta.rs`
  - Add keyword and operator entries.
- `compiler/src/modules.rs`
  - Add cfg elaboration before import traversal.
- `compiler/src/typeck/mod.rs`
  - Teach C ABI predicates about aggregates, unions, tagged enums,
    slices, atomics, and static/extern metadata.
- `compiler/src/hir/types.rs`
  - Extend `Ty` with slice, atomic, union, and layout metadata.
- `compiler/src/hir/items.rs`
  - Extend `Static`, `Struct`, `Enum`, and `Function` records.
- `compiler/src/nir/instr.rs`
  - Add pointer, memory, atomic, fence, TLS, global, slice, and
    layout-offset instructions.
- `compiler/src/nir/lowering.rs`
  - Lower the new AST/HIR constructs.
- `compiler/src/nir/layout.rs`
  - Implement the shared target layout engine.
- `compiler/src/backends/cranelift/driver.rs`
  - Add runtime-profile gating, pointer/atomic/memory lowering,
    entry metadata, and target cfg handling.
- `compiler/src/backends/llvm.rs`
  - Mirror the Cranelift changes (preserve existing uncommitted work).
- `compiler/src/backends/cranelift/abi.rs`
  - Add runtime ABI manifest rows and new import/export rows.
- `noct-cli/src/cmd_build.rs`
  - Add `--runtime-profile`, `--subsystem`, target, and feature
    flags.
- `nestpkg/src/lib.rs`
  - Add `runtime:`, `target:`, and `features:` manifest metadata.

## 5. Per-gap plan

### G1. Runtime-free / no-implicit-runtime compilation profile

**Priority:** P0 must.

**Contract.**

- Add `--runtime-profile runtime-free|hosted`.
- In `runtime-free`, the compiler must not emit implicit calls to
  `noctivue_rt_*` symbols.
- Reject constructs that require implicit runtime helpers:
  - `print`, `println`, string interpolation
  - `String` concatenation, indexing, push/pop, equality
  - list literals, list indexing, list append
  - `assert` and implicit panic paths
  - checked division/remainder and float remainder
  - implicit static map initialization
- Keep raw pointers, integers, floats, fixed arrays, structs/unions
  (once G3/G9 are in), `extern "C"`, explicit intrinsics, `defer`,
  casts, and control flow.
- Manifest `runtime:` metadata is the default; the CLI flag takes
  precedence.
- `RuntimeProfile` is separate from the HIR/NIR `Mode::{Native,
  Managed}`.

**Current state.**

- `compiler/src/backends/cranelift/abi.rs` declares a fixed
  `RUNTIME_IMPORTS` table.
- `compiler/src/backends/cranelift/driver.rs` declares all runtime
  imports unless the module is freestanding.
- `compiler/src/nir/lowering.rs` lowers ordinary language constructs
  to runtime helper calls.

**Implementation.**

- Add a `RuntimeProfile` to `BackendOptions`.
- In `runtime-free`, do not create runtime import declarations.
- Add explicit compiler diagnostics for every construct that would
  require an implicit runtime import.
- Allow explicit `extern` declarations for runtime functions when a
  runtime-free module genuinely needs an external symbol.

**Touchpoints.**

- `compiler/src/backends/cranelift/driver.rs`
- `compiler/src/backends/cranelift/abi.rs`
- `compiler/src/backends/llvm.rs`
- `compiler/src/nir/lowering.rs`
- `compiler/src/typeck/mod.rs`
- `noct-cli/src/cmd_build.rs`

**Tests.**

- Reject each implicit-runtime construct in `runtime-free`.
- Compile a raw-pointer-only kernel in `runtime-free`.
- Assert the kernel object has no `noctivue_rt_*` imports.
- Ensure `hosted` still declares all current runtime imports.

### G2. Pointer arithmetic, provenance, round-trips, raw memory

**Priority:** P0 must.

**Contract.**

Recommended defaults:

- `ptr ± Int` is element-scaled: the integer counts elements, and the
  result is offset by `n * sizeof(pointee)`.
- `ptr1 - ptr2` yields an `Int` element count.
- Pointer arithmetic, pointer casts, and pointer indexing require
  `unsafe`.
- Pointer↔integer casts are allowed only between pointer-width
  integer and pointer types and must round-trip exactly.
- Reject arithmetic on a zero-sized pointee.
- `ptr[i]` is pointer indexing; the index is an element count.

Example semantics:

```text
let p: *const Int = ...
let q: *const Int = p + 1
let n: Int = p - q
```

- `q` is one element past `p`.
- `n` is `1`.
- `p + 1` and `p - 1` are element-scaled.
- `p as Int` and `Int as *const Int` require `unsafe` and exact
  pointer-width match.

**Current state.**

- `compiler/src/typeck/mod.rs` types pointer+int as a pointer but does
  not scale the offset.
- `compiler/src/nir/lowering.rs` emits unscaled `Add`/`Sub` for
  pointer arithmetic.
- Pointer casts exist, but the current lowering does not guarantee
  an address round-trip.

**Implementation.**

- Extend `infer_binop` to scale pointer offsets by the pointee size.
- Add `PtrAdd` and `PtrDiff` NIR instructions.
- Add explicit pointer cast lowering with width checks.
- Require `unsafe` for pointer arithmetic, casts, and indexing.
- Reject zero-sized pointee arithmetic.
- Add backend tests for `-O0` and optimized builds.

**Touchpoints.**

- `compiler/src/ast/mod.rs`
- `compiler/src/parser/grammar.rs`
- `compiler/src/typeck/mod.rs`
- `compiler/src/hir/types.rs`
- `compiler/src/hir/items.rs`
- `compiler/src/nir/instr.rs`
- `compiler/src/nir/lowering.rs`
- `compiler/src/backends/cranelift/driver.rs`
- `compiler/src/backends/llvm.rs`

**Tests.**

- Element-scaled `ptr + 1`, `ptr - 1`.
- Element-count `ptr - ptr`.
- Pointer↔integer round-trip equality.
- Pointer arithmetic outside `unsafe` fails.
- Zero-sized pointee arithmetic is rejected.

### G3. Complete C ABI and OS FFI

**Priority:** P0 must.

**Contract.**

- Extend the C ABI type predicate to allow aggregates: `repr(C)`
  structs, unions, tagged enums, fixed arrays, pointers, and C function
  pointers.
- Add `extern "C" static NAME: T;`.
- Add extern block syntax for imported globals.
- Use a shared target ABI classifier for Windows x64:
  - Scalars use the normal x64 register rules.
  - Aggregates of at most 16 bytes are passed by value in registers.
  - Larger aggregates are passed by a hidden pointer.
- Define `Bool` as one byte, `Char` as four bytes, and do not use
  Noctivue `Char` for Windows `wchar_t`.

**Current state.**

- `compiler/src/typeck/mod.rs::is_c_abi_type` and
  `is_export_c_abi_type` allow only scalars, pointers, `Ptr<T>`, and
  `CFunction<T>`.
- `compiler/src/hir/items.rs::Struct` only records fields and
  `repr_c`.
- `compiler/src/nir/layout.rs` handles only the current scalar and
  struct layout subset.

**Implementation.**

- Add union and layout attribute parsing.
- Add target ABI classification shared by typechecker, Cranelift,
  and LLVM.
- Extend `is_c_abi_type` and `is_export_c_abi_type` to recurse
  into aggregate types.
- Add extern static/global lowering.

**Touchpoints.**

- `compiler/src/parser/grammar.rs`
- `compiler/src/typeck/mod.rs`
- `compiler/src/hir/types.rs`
- `compiler/src/hir/items.rs`
- `compiler/src/nir/layout.rs`
- `compiler/src/backends/cranelift/driver.rs`
- `compiler/src/backends/llvm.rs`

**Tests.**

- Layout `sizeof`, `alignof`, and `offset_of` for structs, unions,
  arrays, and tagged enums.
- By-value calls with aggregate arguments and returns.
- Extern static imports.
- Callbacks passed as `CFunction` values.

### G4. Real statics, zero-initialized data, TLS, constant data

**Priority:** P0 must.

**Contract.**

- `static` and `static mut` become real global storage, not runtime
  static-map calls.
- Static initializers must be constant expressions.
- Zero-initialized statics emit as BSS.
- `const` remains compile-time constant data.
- Add `#[thread_local]` for TLS.
- Static data may specify a section via `#[link_section]`.

**Current state.**

- `compiler/src/nir/lowering.rs` injects `StaticStore` instructions
  into `main`.
- Static storage currently goes through `noctivue_rt_static_load` and
  `noctivue_rt_static_store`.

**Implementation.**

- Add global/static metadata to HIR and NIR.
- Emit real data, BSS, and TLS objects in backends.
- Lower static loads/stores to direct global addresses.
- Preserve the existing runtime fallback only for hosted ABI
  compatibility if old objects still call it.

**Touchpoints.**

- `compiler/src/hir/items.rs`
- `compiler/src/nir/instr.rs`
- `compiler/src/nir/lowering.rs`
- `compiler/src/backends/cranelift/driver.rs`
- `compiler/src/backends/llvm.rs`
- `compiler/src/parser/grammar.rs`

**Tests.**

- Static initialization and mutation across calls.
- Zero-initialized BSS is actually zero.
- Thread-local values are isolated between threads.
- Read-only data is not writable.

### G5. Atomics, volatile access, fences, threads, synchronization

**Priority:** P0 must for core runtime.

**Contract.**

Recommended intrinsics:

- `atomic_load`
- `atomic_store`
- `atomic_compare_exchange`
- `atomic_thread_fence`
- `volatile_load`
- `volatile_store`

- Atomic orderings: `Relaxed`, `Acquire`, `Release`, `AcqRel`, `SeqCst`.
- Unaligned atomics are rejected.
- Threads and mutexes are not language features in v1; they can be
  provided later through `extern "C"` calls or runtime library
  functions.

**Current state.**

- No atomic, volatile, fence, or thread intrinsics exist in NIR.
- The current runtime uses Rust `std::sync` types.

**Implementation.**

- Add NIR instructions for atomic load/store, compare exchange,
  fence, and volatile load/store.
- Lower to Cranelift atomic instructions and LLVM atomic instructions.
- Add ordering metadata.

**Touchpoints.**

- `compiler/src/nir/instr.rs`
- `compiler/src/nir/lowering.rs`
- `compiler/src/backends/cranelift/driver.rs`
- `compiler/src/backends/llvm.rs`

**Tests.**

- Fetch-add and CAS loops.
- Acquire/release ordering tests.
- Volatile load/store.
- Fence ordering.
- Multithreaded stress tests.

### G6. Entry, exports, exit codes, argv/environment, subsystem, and target selection

**Priority:** P0 must.

**Contract.**

Recommended main contract:

- `main` is parameterless.
- `main` may declare `-> Int`.
- The declared return value becomes the process exit code.
- `main -> Unit` means exit code 0.
- `main` with parameters is rejected until argv exists.

Also add:

- `--subsystem console|windows`.
- Export attributes: `#[no_mangle]`, `#[export_name = "..."]`,
  `#[link_name = "..."]`.
- Link section attributes.
- Runtime functions for argv, environment, executable path, and
  current directory.

**Current state.**

- Source `main` becomes exported `noctivue_main` with signature
  `() -> ()`; the return value is ignored.
- The generated Cargo shim exits 0.
- `main` with parameters is rejected.

**Implementation.**

- Define the main entry contract once across interpreter, VM, and
  native backends.
- Add subsystem selection to the direct link driver.
- Add runtime OS layer functions.

**Touchpoints.**

- `compiler/src/ast/mod.rs`
- `compiler/src/parser/grammar.rs`
- `compiler/src/typeck/mod.rs`
- `compiler/src/backends/cranelift/driver.rs`
- `compiler/src/backends/llvm.rs`
- `noct-cli/src/cmd_build.rs`

**Tests.**

- Exit code 0 and nonzero values.
- `--subsystem windows` PE header check.
- argv and environment round trips.
- Parameterized `main` is rejected.

### G7. Object model, sections, archives, selective imports, and linking

**Priority:** P0 must for the direct-link path.

**Contract.**

- Emit per-function sections or COMDAT.
- Group runtime code into selective archives.
- Record DLL imports in object/link metadata.
- Replace the Cargo shim link path with a direct link driver for
  Windows x64.
- Verify no CRT or compiler-rt symbols are imported.

**Current state.**

- `noct build` currently uses a Cargo shim crate and links
  through Cargo/Rust/MSVC.
- Hosted objects declare all `RUNTIME_IMPORTS` rows.

**Implementation.**

- Add object emission options for section and COMDAT selection.
- Add runtime archive layout.
- Add a direct link driver for COFF, likely using `lld-link`.
- Add a post-link audit for unexpected imports.

**Touchpoints.**

- `compiler/src/backends/cranelift/driver.rs`
- `compiler/src/backends/llvm.rs`
- `noct-cli/src/cmd_build.rs`
- `compiler/src/nir/module.rs`

**Tests.**

- Unused optional runtime members are absent from the map.
- No CRT symbols in linked executable imports.
- Deterministic build hashes.

### G8. Raw slices, memory intrinsics, allocator ergonomics, and nullable pointers

**Priority:** P1 should.

**Contract.**

Recommended intrinsics:

- `memcpy`
- `memset`
- `memcmp`
- `mem_alloc`
- `mem_free`

- Raw slice is a builtin `(ptr, len)` pair exposed as `Slice<T>`.
- Nullable pointers remain `Option<Ptr<T>>` or explicit null handling.

**Current state.**

- No first-class slice type.
- No `memcpy`/`memset`/`memcmp` intrinsics.
- Allocator helpers are absent.

**Implementation.**

- Add slice type and indexing.
- Add memory intrinsics with alignment-unknown semantics.
- Add allocator functions.

**Touchpoints.**

- `compiler/src/hir/types.rs`
- `compiler/src/hir/items.rs`
- `compiler/src/nir/instr.rs`
- `compiler/src/nir/lowering.rs`
- `compiler/src/backends/cranelift/driver.rs`
- `compiler/src/backends/llvm.rs`

**Tests.**

- Slice boundary checks.
- Copy/fill/compare over unaligned buffers.
- Allocator alignment stress.
- No libc symbol dependency in runtime objects.

### G9. Remaining C layout and scalar ABI details

**Priority:** P1 should.

**Contract.**

- Add union syntax.
- Add `#[repr(packed)]` and `#[repr(align(N))]`.
- Add tagged enum syntax.
- Add `offset_of`.
- Define `Bool` as one byte and `Char` as four bytes.
- Defer bitfields unless a required API needs them.

**Current state.**

- `compiler/src/nir/layout.rs` handles only the current scalar and
  struct layout subset.
- No unions, packed layouts, explicit enum tags, or `offset_of`.

**Implementation.**

- Extend the shared layout engine.
- Add compile-time `sizeof`, `alignof`, and `offset_of`.

**Touchpoints.**

- `compiler/src/hir/types.rs`
- `compiler/src/hir/items.rs`
- `compiler/src/nir/layout.rs`
- `compiler/src/backends/cranelift/driver.rs`
- `compiler/src/backends/llvm.rs`

**Tests.**

- Layout values for all new type forms.
- `offset_of` matches expected offsets.

### G10. Target/platform conditional compilation and feature selection

**Priority:** P1 should.

**Contract.**

Recommended syntax:

```text
#[cfg(target_os = "windows")]
#[cfg(feature = "accesskit")]
```

Support predicates: `all`, `any`, `not`.

**Current state.**

- No cfg support in the Noctivue parser.
- Target metadata exists only in CLI platform flags.

**Implementation.**

- Add cfg pre-pass after parsing and before import traversal.
- Add target metadata to compiler options and manifest.
- Add package features.

**Touchpoints.**

- `compiler/src/lexer/token.rs`
- `compiler/src/lexer/meta.rs`
- `compiler/src/parser/grammar.rs`
- `compiler/src/modules.rs`
- `compiler/src/hir/types.rs`
- `nestpkg/src/lib.rs`

**Tests.**

- Inactive items and imports are removed.
- Unknown features are rejected.
- Multiple target/feature combinations build.

### G11. Longer-term language ergonomics (not core blockers)

**Priority:** P2 nice.

**Contract.**

- For the core runtime, use concrete structs, free functions, and
  manual dispatch.
- Defer generics, trait objects, and closure captures.

**Current state.**

- Inherent impls and generic impls do not resolve.
- Closures capture by value only.

**Implementation.**

- Track as language work after G1–G13.

### G12. Freestanding/syscall/unwind requirements by platform

**Priority:** P1/P2 later.

**Contract.**

- 1.0.0 targets Windows x64 hosted only.
- Unix freestanding/syscall support is later.
- Generated Noctivue code is non-unwinding for 1.0.0.

**Current state.**

- Freestanding currently supports only a narrow scalar subset.

**Implementation.**

- Deferred.

### G13. ABI manifest, layout assertions, and testing machinery

**Priority:** P1 should.

**Contract.**

- Generate a machine-readable runtime ABI manifest.
- Add compile-time layout assertions.
- Add test layers for compiler, runtime, linker, and CLI.

**Current state.**

- `trial/RUNTIME_ABI.md` is prose.
- ABI definitions are split across Rust source and runtime exports.

**Implementation.**

- Generate the manifest from the compiler ABI table.
- Validate it against runtime object exports.
- Add layout assertion tests.

**Touchpoints.**

- `compiler/src/backends/cranelift/abi.rs`
- `compiler/src/nir/layout.rs`
- `compiler/src/backends/cranelift/driver.rs`
- `trial/RUNTIME_ABI.md`

**Tests.**

- Manifest matches runtime exports.
- Layout assertions match expected values.
- No unexpected imports in linked executables.

## 6. Milestones and sequencing

Recommended sequencing:

1. **Phase 0: G1 + G2**
   - Runtime-free profile.
   - Pointer arithmetic, diff, casts, indexing.
2. **Phase 1: G3 + G9**
   - C ABI aggregates.
   - Unions, packed, align, enum tags, `offset_of`.
3. **Phase 2: G4 + G5**
   - Real statics/BSS/TLS.
   - Atomics, volatile, fences.
4. **Phase 3: G6 + G10**
   - Main/exit contract.
   - Subsystem, argv/env, cfg, features.
5. **Phase 4: G7**
   - Direct link driver, sections, COMDAT, archives, import metadata.
6. **Phase 5: G8 + G13**
   - Slices, memory intrinsics, allocator.
   - ABI manifest and layout assertions.
7. **Later: G11 + G12**
   - Generics, traits, closures.
   - Unix freestanding/syscall.

## 7. File-change map

| Gap | Primary files |
|---|---|
| G1 | `compiler/src/backends/cranelift/driver.rs`, `compiler/src/backends/cranelift/abi.rs`, `compiler/src/backends/llvm.rs`, `compiler/src/nir/lowering.rs`, `compiler/src/typeck/mod.rs`, `noct-cli/src/cmd_build.rs` |
| G2 | `compiler/src/ast/mod.rs`, `compiler/src/parser/grammar.rs`, `compiler/src/typeck/mod.rs`, `compiler/src/hir/types.rs`, `compiler/src/hir/items.rs`, `compiler/src/nir/instr.rs`, `compiler/src/nir/lowering.rs`, `compiler/src/backends/cranelift/driver.rs`, `compiler/src/backends/llvm.rs` |
| G3 | `compiler/src/parser/grammar.rs`, `compiler/src/typeck/mod.rs`, `compiler/src/hir/types.rs`, `compiler/src/hir/items.rs`, `compiler/src/nir/layout.rs`, `compiler/src/backends/cranelift/driver.rs`, `compiler/src/backends/llvm.rs` |
| G4 | `compiler/src/hir/items.rs`, `compiler/src/nir/instr.rs`, `compiler/src/nir/lowering.rs`, `compiler/src/backends/cranelift/driver.rs`, `compiler/src/backends/llvm.rs`, `compiler/src/parser/grammar.rs` |
| G5 | `compiler/src/nir/instr.rs`, `compiler/src/nir/lowering.rs`, `compiler/src/backends/cranelift/driver.rs`, `compiler/src/backends/llvm.rs` |
| G6 | `compiler/src/ast/mod.rs`, `compiler/src/parser/grammar.rs`, `compiler/src/typeck/mod.rs`, `compiler/src/backends/cranelift/driver.rs`, `compiler/src/backends/llvm.rs`, `noct-cli/src/cmd_build.rs` |
| G7 | `compiler/src/backends/cranelift/driver.rs`, `compiler/src/backends/llvm.rs`, `noct-cli/src/cmd_build.rs`, `compiler/src/nir/module.rs` |
| G8 | `compiler/src/hir/types.rs`, `compiler/src/hir/items.rs`, `compiler/src/nir/instr.rs`, `compiler/src/nir/lowering.rs`, `compiler/src/backends/cranelift/driver.rs`, `compiler/src/backends/llvm.rs` |
| G9 | `compiler/src/hir/types.rs`, `compiler/src/nir/layout.rs`, `compiler/src/backends/cranelift/driver.rs`, `compiler/src/backends/llvm.rs` |
| G10 | `compiler/src/lexer/token.rs`, `compiler/src/lexer/meta.rs`, `compiler/src/parser/grammar.rs`, `compiler/src/modules.rs`, `compiler/src/hir/types.rs`, `nestpkg/src/lib.rs` |
| G11 | `compiler/src/hir/types.rs`, `compiler/src/hir/items.rs`, `compiler/src/nir/lowering.rs`, `compiler/src/backends/cranelift/driver.rs`, `compiler/src/backends/llvm.rs` |
| G12 | `compiler/src/backends/cranelift/driver.rs`, `compiler/src/backends/llvm.rs`, `compiler/src/nir/instr.rs` |
| G13 | `compiler/src/backends/cranelift/abi.rs`, `compiler/src/nir/layout.rs`, `compiler/src/backends/cranelift/driver.rs`, `trial/RUNTIME_ABI.md` |

## 8. Non-goals

For SDK 1.0.0, the following are explicitly out of scope:

- Full GUI parity with the current Rust runtime.
- Full Rust/C++ performance parity.
- Full generics, trait objects, and closure captures.
- Unix freestanding/syscall support.
- Replacing the existing hosted Cranelift/LLVM backends wholesale
  unless a gap plan explicitly requires it.

## 9. Approval request

Approve the recommended defaults in section 3, or amend them before
any code is written.

---

Status of this plan relative to the original report:

- This plan covers every G1–G13 gap listed in
  `trial/RUNTIME_NATIVE_IN_NOCTIVUE.md`, with contracts, current
  state, implementation direction, touchpoints, and tests.
- Sign-off decisions are collected in section 3.
- After sign-off, the P0 slice (G1 + G2) is the recommended first
  coding step.
