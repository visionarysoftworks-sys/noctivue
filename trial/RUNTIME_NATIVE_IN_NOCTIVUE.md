# Can `runtime-native` be rewritten in Noctivue?

**Research report for SDK 1.0.0**  
Date: 2026-12-28  
Scope: feasibility, language/compiler/backend gaps, dependency research for
`libs/` and `stdlib/packages`, runtime architecture, direct-link packaging,
performance plan, draft scaffold, migration phases, and project impact.

This report is decision input, not an implementation. It was produced by
reading the current checkout and measuring this workspace. No compiler,
runtime, CLI, SDK, or library source was changed for this report.

Related documents:

- `trial/README.md` — D7 goal: remove the Rust static library and C runtime
  dependency from the SDK, leaving at most a bundled linker.
- `trial/RUNTIME_ABI.md` — native runtime ABI v1 contract (modified in the
  current working tree; treated as current).
- `trial/FINDINGS.md` and `trial/findings1.md` — earlier trial probes. Some
  status claims are stale, so this report treats current source and
  `website/docs/reference/status.md` / `gaps.md` as authoritative.
- `DEVELOPMENT.md` — workspace architecture and execution paths (untracked in
  the current tree).

---

## 1. Verdict and recommendation

### 1.1 Short answer

**Architecturally, yes: `runtime-native` can be rewritten in Noctivue.
Practically, it is not a drop-in rewrite today, and “rewrite all 186 exports”
is not a realistic SDK 1.0.0 deliverable by itself.**

A credible SDK 1.0.0 outcome has three separate parts:

| Part | SDK 1.0.0 verdict | Reason |
|---|---|---|
| Core runtime (`noctivue_rt_*`, 46 exports) and dashboard hooks (2 exports) | **Feasible and recommended.** | The required surface is mostly allocation, strings/lists, ARC, statics, I/O, env, time, math traps, and panics. Once the compiler gaps in §5 are closed, this is a medium-sized Noctivue program. |
| Build and link pipeline | **Must change in the same release.** | Rewriting runtime source while keeping the Cargo shim leaves Cargo, rustc, the Rust standard library, MSVC/CRT, and the multi-gigabyte build cache in the user's workflow. The current build path is the dominant packaging footprint. |
| Full GUI/platform runtime (138 `noctivue_gui_*` exports across Windows, Linux, macOS, Android, optional Skia/accessibility, plus the Node foreign-runtime bridge) | **Not a drop-in 1.0.0 rewrite.** Stage it or bridge it. | `gui_windows.rs` alone is 163 KB / 5,117 lines of Win32, GDI/GDI+, IME, HiDPI, layout, and widget behavior; the experimental cross-platform host is another 153 KB. Porting and validating all of it while also changing the compiler and linker is a larger program than the core runtime. |

So the honest answer to “can `runtime-native` be rewritten in Noctivue for
SDK 1.0.0?” is:

> **The core runtime and native build path can be replaced in Noctivue for
> 1.0.0. A complete replacement of every GUI and platform adapter is possible
> in the language, but should be a staged follow-on (or an optional legacy
> compatibility component) rather than a prerequisite for the 1.0.0 toolchain.**

### 1.2 What the 1.0.0 release can claim

For Windows x64, the supported SDK host for 1.0.0:

1. **Core runtime:** `lib/noctivue/runtime-native` is Noctivue source compiled
   ahead of time into a COFF runtime object/archive. No Rust source, Cargo.toml,
   `rustc`, or Cargo registry is required to build a program.
2. **Native builds:** `noct build` compiles the program object and links it
   directly against the prebuilt Noctivue runtime objects using a bundled
   lightweight linker. No generated Cargo workspace, no `cargo build`, no
   MSVC toolchain, and no CRT startup dependency.
3. **GUI:** either (a) the Windows GUI subset required by the shipped
   `stdlib/gui` surface is ported to Noctivue within the 1.0 cycle, or
   (b) GUI support is clearly labeled as using an optional compatibility
   component that is not part of the core SDK download. Do **not** claim
   “runtime-native is entirely written in Noctivue” while silently shipping
   the Rust GUI library.
4. **Portability:** Linux, macOS, Android, and Wasm GUI adapters remain
   experimental/deferred. The language work is designed to support them, but
   live platform acceptance is separate work.

### 1.3 Why not just port the source and keep the linker?

The user-facing pain is the >1 GB Rust/C-linker packaging footprint. On this
machine, measured today:

| Location | Size | Files |
|---|---:|---:|
| Repository `target/` | 55,394.6 MB | 153,661 |
| `%TEMP%\noctivue-target-cache` | 6,073.3 MB | 5,443 |
| `~/.cargo/registry` | 1,037.3 MB | 50,690 |
| Staged SDK (`target/sdk/noctivue-0.0.1-x86_64-pc-windows-msvc`) | 51.31 MB | 1,204 |
| Staged `runtime-native` source alone | 0.24 MB | — |
| Debug `noct.exe` | 39.62 MB | — |
| Release `noct.exe` | 10.95 MB | — |

The staged SDK is only ~51 MB because it ships source and relies on the host's
Rust/C toolchains. A user who actually runs `noct build` pays for the Cargo
registry, compiled dependency artifacts, crate compilation, and the MSVC linker.
That is the footprint to eliminate. Replacing 641 KB of Rust runtime source
with 641 KB of Noctivue source achieves nothing for footprint if `noct build`
still generates a Cargo shim and calls `cargo` + `rustc` + `link.exe`.

Conversely, eliminating Cargo/MSVC makes the SDK self-contained but does not
by itself make the runtime language-expressible. Both halves are required.

---

## 2. Baseline: the runtime and toolchain today

### 2.1 Native runtime surface

`runtime-native` is **18 Rust files, 641,000 bytes** (about 641 KB), with the
largest files being:

| File | Bytes | Lines | Role |
|---|---:|---:|---|
| `gui_windows.rs` | 163,154 | 5,117 | Win32/GDI/GDI+ window host, drawing, input, IME, HiDPI |
| `gui_native.rs` | 153,071 | 4,616 | Linux/macOS/Android WinIT + softbuffer/fontdb/fontdue/image host |
| `gui_gesture.rs` | 50,373 | 1,211 | Gesture recognition and scroll/animation helpers |
| `skia_backend.rs` | 46,493 | 1,388 | Optional Skia renderer |
| `lib.rs` | 44,648 | 1,209 | Core `noctivue_rt_*` exports and runtime state |
| `gui_scroll.rs` | 27,569 | 869 | Scroll state/animation |
| `gui_web.rs` | 24,924 | 688 | Web/WASM-facing GUI bridge |
| `foreign_runtime.rs` | 23,852 | 653 | Node.js JSON-lines foreign runtime bridge |
| others | 106,920 | — | accessibility, animation, registry, text, offset, WASM, tuning |

The exported C ABI has **186 `noctivue_*` functions**:

- **46 `noctivue_rt_*`** core runtime functions: 41 appear in the compiler's
  `RUNTIME_IMPORTS` table, plus 5 additional FFI/legacy runtime exports
  (`string_to_cstr`, `cstr_free`, `str_from_str`, `div_by_zero`, `strlen`).
- **138 `noctivue_gui_*`** GUI/platform functions.
- **2 `noctivue_dashboard_*`** demonstration exports
  (`noctivue_dashboard_echo`, `noctivue_dashboard_arith`).

The compiler currently declares **43 rows** in `RUNTIME_IMPORTS`
(`compiler/src/backends/cranelift/abi.rs`): **41 `noctivue_rt_*` symbols plus
the 2 dashboard symbols**. The table is:

```text
print, alloc,
arc_alloc, arc_retain, arc_load, arc_release,
static_load, static_store,
list_get, string_char_at, list_append,
panic,
str_from_parts, str_from_int, str_from_float, str_from_bool,
str_from_char, str_concat,
sleep_ms, fs_exists, io_write, io_writeln, env_set, log_emit,
http_server_register, http_server_shutdown,
checked_sdiv, checked_udiv, checked_srem, checked_urem, frem,
http_get, http_post, http_server_start, http_server_serve,
char_gt, char_le, string_push, string_pop, string_eq, char_eq,
dashboard_echo, dashboard_arith
```

Every one of those 43 table symbols must exist in a hosted link, whether or
not a program uses it. `abi.rs` documents this as the “HOSTED LINK RULE” after
deleting `string_eq`/`char_eq` broke every native test under MSVC. That
all-or-nothing property matters for the rewrite and for dead-code elimination
(§3.3).

The stdlib's GUI layer (`stdlib/gui`) contains **105 `extern "C"` declarations
covering 101 distinct `noctivue_*` names** (Windows 45, scroll 22, accessibility
10, gesture 10, motion 8, text 6, render offset 4). Those declarations bind
directly to runtime symbols; the upper widgets/layout modules are
platform-neutral Noctivue code.

`runtime-native` dependencies (`runtime-native/Cargo.toml`):

- **Mandatory:** `serde_json = "1.0"`, used only by `foreign_runtime.rs` for
  the Node worker JSON line protocol.
- **Windows mandatory:** `windows-sys 0.61.2` with Foundation, GDI,
  LibraryLoader, Threading, HiDPI, IME, KeyboardAndMouse, WindowsAndMessaging
  features. `gdiplus` is linked declaratively/dynamically in `gui_windows.rs`.
- **Optional:** `wasmtime` (Wasm), `skia-safe` / `glutin` /
  `raw-window-handle` (Skia / Skia GL), `accesskit` / `accesskit_winit` /
  `accesskit_windows` (accessibility). Default features are empty.
- **Linux/macOS:** `fontdb`, `fontdue`, `image`, `softbuffer`, `winit`.
- **Android:** same plus `jni` / `android-native-activity`.

Core `lib.rs` internals also rely on Rust `std`: `std::alloc`, `Box`, `Vec`,
`HashMap`, `HashSet`, `Mutex`, `OnceLock`, `AtomicUsize`, `CString`/`CStr`,
`std::time`, `std::fs`, `std::env`, and `std::process::exit`. Strings and lists
are mostly process-lifetime allocations; `STATIC_VALUES` and `ARC_HANDLES` are
global locked maps; ARC handles are validated against the global set on every
access. The HTTP functions (`noctivue_rt_http_*`) are placeholders/stubs, and
the server registry is in-memory state only.

### 2.2 The current native build path

`noct-cli/src/cmd_build.rs` builds native executables by creating a temporary
Cargo package:

1. Emit the program's machine object (for example `module.obj`) with Cranelift.
2. Resolve `runtime-native` from `NOCT_RUNTIME_NATIVE`, the installed SDK's
   `lib/noctivue/runtime-native`, or the checkout.
3. Stage `Cargo.toml` with a path dependency on `runtime-native`; copy the
   checkout's `Cargo.lock`.
4. Generate `main()` (or `android_main`) that calls `noctivue_main`.
5. Generate `#[used] static ROOT_RUNTIME` rooting all 43 `RUNTIME_IMPORTS`
   symbols and `ROOT_GUI_RUNTIME` rooting two GUI symbols, so the linker keeps
   them in the Rust staticlib.
6. Generate `build.rs` with `cargo:rustc-link-arg=<module.obj>`.
7. Run `cargo build --quiet` with `CARGO_TARGET_DIR` set to
   `<temp>/noctivue-target-cache` (overridable with `NOCT_BUILD_CACHE`).
8. Let `rustc` compile the runtime and Cargo invoke the platform linker, with
   the C linker/CRT startup from the host.

The SDK packager (`tools/package-sdk/package-sdk.ps1`) copies `runtime-native`
into `lib/noctivue/runtime-native` and states in
`tools/package-sdk/README.md`: “Native builds still require `cargo` and a C
linker on the host.” Only Windows x64 is a supported 1.0.0 SDK host.

There is already a freestanding object path in `cmd_build.rs` and
`compiler/src/backends/cranelift/driver.rs` (`compile_to_freestanding_object_bytes`,
target `x86_64-unknown-none`), but it is a narrow probe profile, not a hosted
runtime target. It rejects aggregates/user-defined types, modules without
`main`, non-`Unit` main, non-scalar instructions, and externs. It is useful as
a starting point for a “no runtime” lowering profile, not as the shipping
runtime compiler profile.

### 2.3 Current language boundary relevant to a runtime

Current docs and source show a useful systems surface already working:

- Raw pointers `*const T` / `*mut T`, `&x`, `&mut x`, dereference only inside
  `unsafe`, `null` pointer literals/comparisons.
- `sizeof(expr)` and `alignof(expr)`.
- `const`, `static`, `static mut`, `defer`, `extern "C" fn`,
  `#[link(name = "...")]`, `unsafe` foreign calls, and
  `extern "C" export fn` (note: docs say the `export extern "C" fn` order is
  rejected; the accepted order is `extern "C" export fn`).
- Structs, enums, generics, traits with concrete `impl Trait for Type`,
  closures capturing values, `Option`/`Result`/`?`/`??`, fixed arrays, lists
  with `.push` on `var` locals.
- C ABI import/export types are limited by `compiler/src/backends/mod.rs`:
  integers, floats, `Bool`, `Char`, `Unit` (in allowed positions), pointers,
  `Ptr<T>`, `CFunction<fn(...)->...>`. `String` is accepted only as an opaque
  runtime header pointer in some import positions; aggregate C ABI values are
  rejected.

Confirmed gaps that directly block a runtime written in Noctivue are detailed
in §5. The most consequential are:

- pointer arithmetic does not offset (`p + 1` remains `p`, `p - p` is `0`), and
  pointer → integer → pointer casts do not round-trip to an equal pointer;
- no unions, packed/aligned layouts, or real statics/TLS/data-section objects
  (`static` compiles to a runtime `HashMap<u64, u64>` behind a mutex);
- no atomics, volatile memory access, threads, TLS, or memory-ordering
  primitives;
- aggregate C ABI arguments/returns are rejected, so the runtime cannot call
  most Win32 APIs directly;
- there is no no-implicit-runtime compilation profile: `print`, `String`
  operations, list operations, formatting, etc. lower to calls to the runtime
  being built;
- hosted linking declares all runtime imports unconditionally, and object
  compilation does not yet offer the function-section/COMDAT or archive-member
  selection needed to dead-strip unused runtime pieces;
- `main` lowers to `noctivue_main() -> ()`; return values/exit codes, `argv`,
  console/subsystem selection, and entry-point control are absent or ignored;
- no target/platform conditional compilation or feature selection for
  Windows/Linux/macOS/Android variants;
- no stable symbol visibility/archive/import-library emission metadata beyond
  the simple `#[link]` declaration.

---

## 3. Footprint: why the build pipeline must be replaced too

### 3.1 Cargo shim cost

The Cargo shim is the source of all four large footprint sources:

1. **Cargo registry (~1 GB):** `wasmtime`, `skia-safe`, `windows-sys`,
   `serde_json`, `winit`, `fontdb`, `fontdue`, `image`, etc. are resolved and
   downloaded even when optional features are off, because Cargo metadata and
   feature unification still touch the dependency graph. The registry is
   shared across projects and keeps growing.
2. **Per-user build cache (~6 GB):** `CARGO_TARGET_DIR` in the temp directory
   caches compiled `.rlib`, `.d`, incremental artifacts, and link outputs
   across builds. Debug builds of the runtime and dependencies dominate.
3. **Repository `target/` (~55 GB in this checkout):** all workspace crates,
   proc macros, test binaries, debug info, and derived build products.
4. **Runtime binary sizes:** debug `noct.exe` is ~40 MB and release `noct.exe`
   ~11 MB; a linked Rust runtime staticlib adds CRT startup and staticlib
   members even when most of the runtime is unused because the shim roots all
   imports.

Replacing the runtime source while leaving any of this intact gives users a
new language implementation with the same storage and toolchain problem.

### 3.2 Linker and CRT are separate from Rust

A Rust-free runtime still needs a PE executable. Today that is produced by
`rustc` invoking `link.exe` (MSVC) or another platform linker, with C runtime
startup (`mainCRTStartup`), default libraries, stack probes, and compiler
builtins. The D7 goal allows “a bundled linker”; it does not require the
operating system's C toolchain.

The rewrite should explicitly target **no CRT** on Windows x64:

- Generated executable entry point (`/ENTRY:noctivue_entry` or PE
  `AddressOfEntryPoint`) is emitted by the toolchain/runtime, not
  `mainCRTStartup`.
- Entry obtains process arguments/console handles from the OS and calls the
  program's `noctivue_main`; it exits with the program's defined status via
  `ExitProcess` or returning from the raw entry point.
- Runtime uses Win32 APIs (`GetStdHandle`, `WriteFile`, `ReadFile`,
  `HeapAlloc`/`VirtualAlloc`, `CreateThread`, etc.) directly through
  `extern "C"` imports. Kernel32/User32/GDI32/GDI+ are DLLs, not CRT.
- No default C libraries are linked (`/NODEFAULTLIB` equivalent).
- The compiler/runtime must not emit unresolved calls to `memcpy`, `memset`,
  `memmove`, `__chkstk`, division helpers, `__security_cookie`, or unwinding
  routines. Either lower these inline, provide them in the Noctivue runtime, or
  use compiler-rt-like helpers written in Noctivue. This must be audited with
  an unresolved-symbol test on every release.
- No C++ exceptions/SEH-dependent unwinding is required by the runtime. If
  generated code needs Windows x64 unwind metadata for debuggers/stack walking,
  the backend/linker must emit valid `.pdata`/`.xdata`; test deliberately
  crashing debug builds and debugger stacks. A leaf-only no-unwind mode can be
  the initial fallback while this is audited.

### 3.3 All-or-nothing imports and dead stripping

Two facts combine badly if the rewrite simply compiles all runtime code into
one object:

1. Hosted linking declares all 43 `RUNTIME_IMPORTS` regardless of use.
2. Direct single-object linking without per-function sections pulls every
   function and every transitive Win32 import (GUI, Skia, accessibility,
   networking) into the executable.

Recommended design:

- Compile the runtime with **one COFF section per function** (or COMDAT
  function symbols) and mark data similarly where useful.
- Link with **section GC** (`/OPT:REF` on COFF, or the custom linker's
  reachability pass), and use a **selective archive** for optional subsystems:
  core ABI archive always linked; GUI/net/foreign/accessibility archive members
  pulled only when the program references their symbols.
- Keep the 43 core imports in a small mandatory “ABI shim” object so the hosted
  contract still holds; keep the heavier implementations behind it.
- Add linker-map output and an unresolved/undefined symbol gate in CI.
- Replace the compiler's declared-import model with per-use imports where
  possible (declare only referenced imports), or make the shim cheap enough
  that all 43 are harmless. Per-use is cleaner for freestanding and dead-code
  elimination, but must preserve the hosted-link test contract.

### 3.4 Linker options

| Option | Pros | Cons | Verdict |
|---|---|---|---|
| Keep Cargo + MSVC | Least work now | Does not solve footprint; requires Rust + C toolchain; >1 GB registry/cache | Reject |
| Bundle `lld-link` + generated minimal import libraries + Noctivue runtime objects | Small (typically a few MB), mature COFF/PE support, fast, supports PDBs/debug info, can link with no CRT (`/NODEFAULTLIB`, `/ENTRY`) | Still an external C/C++-ecosystem linker binary (LLVM); must generate/ship import libraries for allowed Win32 DLLs; must ensure no CRT default libs; licensing/versioning to track | **Recommended 1.0.0 pragmatic path** |
| Pure-Noctivue/Rust PE/COFF linker inside `noct` (or a small bundled internal tool) | No external linker, direct generation of PE import descriptors from `#[link]` metadata, full control over entry/subsystems/reproducibility, best long-term story | Significant work: COFF parsing, relocations (x64), section merging, PE headers, imports/exports, base relocations, TLS, debug/PDB optional, `.pdata` unwinding, manifest/resources | **End state; stage after 1.0 or in parallel** |
| Freestanding only (no hosted OS APIs) | Tiny, proves no-CRT path | Cannot run normal programs, GUI, files, etc. | Useful test profile, not product |

Important nuance for the bundled-linker path: `lld-link` alone is not enough
for direct Win32 imports unless import libraries are available. The SDK should
generate minimal COFF import libraries for the fixed Win32 DLL set (kernel32,
user32, gdi32, gdiplus, shell32, ole32, comdlg32, imm32, etc.) from the
runtime's declared API list, or the custom linker should synthesize PE import
descriptors directly. Do not make users install the Windows SDK just to get
`kernel32.lib`/`user32.lib`. Keep the import surface explicit and audited so
the SDK does not bundle unrestricted OS import libraries.

---

## 4. Feasibility architecture: bootstrapping a runtime in Noctivue

### 4.1 The bootstrap circle

A runtime written in Noctivue faces a circular dependency:

```text
Noctivue source ──compiler──> object code
      ^                          │
      │ needs runtime primitives │
      └──── calls runtime ───────┘
```

Ordinary Noctivue programs lower implicit operations (`String` concatenation,
list append/index, interpolation, `print`, `panic`, static access) to
`noctivue_rt_*` imports. The runtime itself cannot depend on those imports,
because it is what defines them.

The escape is a **kernel/runtime compilation profile**:

- An attribute/flag marks a module or package as **runtime-free** (suggested
  name: `--profile=runtime` or `#[no_implicit_runtime]` at package level;
  choose one and document it).
- In this profile, the compiler rejects any implicit runtime operation unless
  explicitly implemented by the source: `print`, `String` literals/ops beyond
  raw pointers, list append/index helpers, formatting, implicit panic calls,
  implicit statics maps, and managed-mode operations. The core runtime uses raw
  pointers, integer types, explicit `extern` calls, and manually laid out
  memory instead.
- The profile permits compiler intrinsics that lower inline (pointer
  arithmetic, loads/stores, atomics, `memcpy`-style loops) and direct calls to
  `extern "C"` imports.
- A **managed runtime layer** can then be compiled in the ordinary profile or a
  second “runtime user” profile: it implements `String`, lists, ARC, and
  statics on top of the kernel, and is allowed to use explicit runtime calls
  that resolve to itself (or to kernel helpers) with a flag that says “this
  module defines the runtime symbols; do not emit implicit declarations for
  them.”
- The compiler must still be able to compile the runtime with the *current*
  compiler during bootstrap. The first milestone can compile the Noctivue
  runtime sources with the existing Rust `noct` binary (its Cranelift backend);
  no self-hosted compiler is required. But the generated object must obey the
  runtime-free profile so it has no references back into the Rust runtime.
- Tests must verify zero unexpected undefined symbols in the runtime object.
  A bootstrap smoke test links a Noctivue runtime object with a tiny Noctivue
  program through the new direct linker and runs it on Windows x64.

### 4.2 Suggested layers

```text
┌──────────────────────────────────────────────────────────────────────┐
│ Application / stdlib (managed profile, uses runtime imports)          │
├──────────────────────────────────────────────────────────────────────┤
│ Managed ABI layer: strings, lists, ARC handles, statics, print/io,   │
│ env/fs/time, math traps, panic; defines the 43 noctivue_rt_* symbols  │
├──────────────────────────────────────────────────────────────────────┤
│ Kernel layer (runtime-free profile): raw memory, pointers, atomics,  │
│ TLS, slices, manual layouts, panic/abort, allocator, handle tables   │
├──────────────────────────────────────────────────────────────────────┤
│ Platform layer: Win32 imports (or Unix syscalls/libc on later OSes);  │
│ startup/entry, threads, synchronization, files, clock, network       │
├──────────────────────────────────────────────────────────────────────┤
│ OS / DLLs / kernel                                                    │
└──────────────────────────────────────────────────────────────────────┘
```

GUI is a separate adapter layer above the same kernel:

```text
stdlib/gui platform-neutral model ──> GUI adapter ABI (noctivue_gui_*)
                                      ├─ Windows (Win32/GDI/GDI+) [port]
                                      ├─ Linux/macOS/Android [deferred]
                                      └─ optional Skia/accessibility [deferred]
```

### 4.3 Memory model and allocator

The ABI v1 passes strings/lists as pointers to headers and values as `i64`.
The new runtime must preserve the observable layout expected by
`trial/RUNTIME_ABI.md` and by code generated today. Design choices:

- **Core allocator:** build a small allocator on Windows `VirtualAlloc` /
  `HeapAlloc` or a custom arena + free-list allocator. It must provide aligned
  allocation and `realloc`/free semantics internally. Process-lifetime
  leaks are acceptable only where ABI has no release function; do not add
  free calls the compiler never makes unless a versioned ABI adds them.
- **String/list objects:** use explicit header layout (length, capacity,
  flags, data) matching the current ABI. Prefer arena/size-class allocation;
  avoid Rust `Box`/`Vec` equivalents that allocate on every small operation.
- **ARC:** replace `HashSet<usize>` + mutex validation with a dense handle
  table/slab whose entries contain generation, refcount (atomic or
  single-threaded), and payload. A handle can encode index + generation; O(1)
  load/retain/release. Decide documented thread-safety; if handles may cross
  threads, use atomics; otherwise enforce/check owner thread in debug builds.
- **Statics:** ideally compile `static`/`static mut` to real data-section
  symbols in the runtime-free profile, eliminating `HashMap<u64, u64>`. If the
  compiler cannot yet expose direct static symbols, use a dense table indexed
  by compiler-assigned IDs with no lock for thread-local/static values, or a
  lock only for the slow initialization path. Plan to migrate to direct
  symbols; this is the ABI-compatible fast path.
- **Panics:** aborting panic path with no unwinding; call `ExitProcess` or
  `abort` equivalent. Panic messages use explicit raw string building (or a
  preallocated static buffer) in kernel code.
- **Initialization:** no global constructors or TLS callbacks required
  initially. Use lazy, idempotent initialization or an explicit
  `noctivue_runtime_init()` called by the entry stub before `noctivue_main`.
  The ABI can add an init call without changing user-facing symbols.

### 4.4 ABI strategy

Preserve ABI v1 during the rewrite:

- Keep all 43 `RUNTIME_IMPORTS` signatures and semantics identical so existing
  generated objects and tests remain valid.
- Keep all 46 `noctivue_rt_*` names and the 2 dashboard exports.
- Do not redesign GUI ABI while porting; port symbol-for-symbol or stub
  explicitly if a platform feature is deferred.
- Version any new ABI (e.g., slices, explicit alloc/free, init) behind a new
  runtime contract (`RUNTIME_ABI.md` v2) and keep v1 shims until the compiler
  emits v2 only. A direct-link toolchain checks the runtime ABI manifest and
  fails early on mismatch.
- Add an ABI manifest (`runtime-abi.json` or generated header) listing symbol,
  signature, calling convention, required DLL imports, and object membership.
  The compiler, runtime build, linker, and tests all consume the same manifest
  to prevent drift. `trial/RUNTIME_ABI.md` is the prose contract; a machine
  manifest should accompany it.

## 5. Missing language, compiler, backend, and tooling capabilities

This section distinguishes **must-have** gaps (the runtime cannot be written and
linked without them), **should-have** gaps (the runtime is painful, slow, or
unsafe without them), and **quality-of-life** gaps (nicer runtime code, not
bootstrapping blockers). Each item gives current evidence, why the runtime
needs it, and a concrete implementation route through parser/typechecker/NIR/
backend/CLI.

### 5.1 Priority summary

| ID | Capability | Priority | Blocks |
|---|---|---|---|
| G1 | Runtime-free / no-implicit-runtime compilation profile | **P0 must** | Any runtime source beyond tiny raw-pointer kernels |
| G2 | Pointer arithmetic, provenance, pointer↔integer round-trip, raw buffer ops | **P0 must** | String/list headers, allocator, Win32 structs, slices, vtable/table walking |
| G3 | Complete C ABI: aggregate by-value args/returns, unions, packed/aligned structs, extern globals/statics, callbacks | **P0 must** | Nearly every Win32/GDI+/WinSock/Node call |
| G4 | Real static storage, zero-init data/BSS, TLS, constant data/sections | **P0 must** | Runtime tables, globals, thread-local state, eliminating locked static map |
| G5 | Atomics, volatile loads/stores, compiler fences, ordering, thread/TLS intrinsics | **P0 must** | ARC/refcounts, one-time init, GUI/window registries, safe shared state |
| G6 | Entry/export/exit/argv/subsystem/target-conditional compilation | **P0 must** | Windows GUI vs console subsystem, `noctivue_main`, OS startup, platform modules |
| G7 | Object/link model: per-function sections/COMDAT, archives, selective imports, import metadata, linker invocation | **P0 must** | Direct link without Cargo/MSVC and without pulling all GUI/CRT code |
| G8 | Raw slices/spans, `memcpy`/`memset` primitives, explicit allocator ergonomics, nullable/optional pointer patterns | **P1 should** | Performant, maintainable runtime instead of pointer+index bugs |
| G9 | Slices as ABI types, struct return ABI calibration, `repr(C)` enum tags, bitfields, alignas/packed controls | **P1 should** | Win32 structs with bitfields/unions, FFI wrappers, future ABI v2 |
| G10 | Target/platform configuration (`windows`/`linux`/`macos`/`android`), feature flags, compile-time constants/sizeof | **P1 should** | One runtime codebase with platform modules, no dead platform imports |
| G11 | Generic `impl`, trait objects, associated constants/types, better closures | **P2 nice** | Runtime architecture elegance; not required for core (manual vtables/concrete types work) |
| G12 | Freestanding system-call startup / Unix ABI layer | **P1/P2 later** | Linux/macOS core parity without libc; Windows is 1.0.0 host |
| G13 | Machine-readable ABI manifest, const assertions, layout tests, cross-compile flags | **P1 should** | Drift control and CI across runtime/compiler/linker |

Now the details.

### G1. Runtime-free / no-implicit-runtime compilation profile

**Current state.** The compiler assumes a runtime for ordinary language
constructs. `print`, `println`/interpolation, string concatenation/indexing/
push/pop/equality, list index/append, `static`/`static mut`, `panic`/assertion
paths, checked integer division/remainder, float `%`, and more lower to
`noctivue_rt_*` imports (`compiler/src/backends/cranelift/abi.rs`,
`lower.rs`). `validate_freestanding_module` in `driver.rs` rejects aggregates,
user-defined types, modules without `main`, non-`Unit` main, and non-scalar
instructions—a start, but not a usable runtime compilation mode. There is no
per-package flag saying “this module defines the runtime; do not emit implicit
runtime calls.”

**Why the runtime needs it.** A runtime cannot depend on its own managed
helpers without a bootstrap split. `String` concatenation inside the runtime
would lower to `noctivue_rt_str_concat`, which is the function being defined.

**How to add.**

1. **Surface:** add a package/module attribute or CLI profile flag. Suggested
   syntax (choose one, avoid inventing multiple): module attribute
   `#[no_implicit_runtime]` on a package entry module, or
   `noct build --profile runtime` / `--runtime-profile`. CLI must pass it into
   compiler options and record it in the object metadata.
2. **Typechecker:** in this profile, reject constructs requiring implicit
   runtime helpers with clear errors naming the construct:
   - `print`/`println`/string interpolation → require explicit calls or raw
     string building;
   - `String` literal/concatenation/index/push/pop/equality unless explicitly
     using a declared raw-string helper;
   - list literals/`.push`/indexing, implicit bounds checks, formatting;
   - `assert` / implicit panic paths → explicit panic function or
     `@abort` intrinsic;
   - implicit `static` map lowering — require real static support (G4) or
     explicit global functions.
   Keep raw pointers, integers, floats, structs/unions, fixed arrays, pointers,
   `extern "C"`, explicit intrinsics, `defer`, casts, and control flow.
3. **NIR:** add explicit intrinsics/ops rather than hidden imports:
   `Load`/`Store` with alignment/volatile flags, `Memcpy`/`Memset` (or expose
   inline loop), `PtrAdd`/`PtrDiff`, `PtrToInt`/`IntToPtr`, `AtomicRmw`,
   `AtomicCas`, `Fence`, `TlsAddr`, `SymbolAddr`, `Trap`/`Abort`. Backends lower
   these directly to Cranelift/LLVM operations or inline instruction
   sequences. Make runtime-call lowering opt-in through explicit `extern`
   declarations in runtime profile.
4. **Lowering/codegen:** take a `RuntimeMode::{Hosted, RuntimeFree}` flag in
   Cranelift/LLVM driver; in `RuntimeFree`, never build the `RtIds` lazy imports
   and never synthesize calls to them. Reject any leftover helper call with an
   internal compiler error plus source location, not a missing-symbol surprise
   at link time.
5. **Bootstrap layers:** allow a second profile `RuntimeProvider` (or module
   attribute) for managed-layer `.nv` files that export runtime symbols and may
   call kernel functions. It should permit managed `String`/lists only when
   their helper calls resolve to symbols defined in the same archive (or be
   explicit `extern` calls). The simplest v1 is: kernel in RuntimeFree; managed
   layer written with raw pointers/slices and explicit exports; ordinary
   user programs remain Hosted.
6. **Tests:** compile a file using every rejected construct in RuntimeFree and
   assert diagnostics; compile the kernel runtime object and assert it has
   only explicitly declared undefined symbols (see G7).

### G2. Pointer arithmetic, provenance, round-trips, raw memory

**Current state.** Docs (`status.md`/`gaps.md`) and lowering confirm:

- `p + 1` stays at `p`; `p - p` yields `0`. Pointer arithmetic does not scale
  or offset.
- Casting a pointer to an integer and back does not reliably compare equal to
  the original pointer (the lowering uses integer bitcasts/values without a
  stable address round-trip model).
- Dereference works inside `unsafe`; indexing raw pointers like `p[i]` is not a
  documented working surface (existing `stdlib/strings/ffi.nv` does use
  `ptr[i]`, but the runtime cannot rely on undefined corner behavior without
  tests).
- `null` is only a pointer literal/comparison; there is no general nullable
  pointer beyond `Option<Ptr<T>>` (which may not have a niche layout).

**Why the runtime needs it.** Every C ABI struct field access, array walk,
UTF-8 string scan, list element access, allocator free-list, and Win32 buffer
requires `ptr.add(n)` / pointer diff / integer round-trip. The runtime also
needs to build pointers to fields inside objects and pass them to OS APIs.

**How to add.**

1. **Typechecker/parser:** define and document pointer arithmetic semantics:
   - `*T + Int` / `*T - Int` / `*mut T` variants scale by `sizeof(T)`; result
     same pointer type. Reject arithmetic on `*const Unit`/opaque or require
     explicit byte pointer `*u8`.
   - pointer − pointer yields byte or element difference; choose one
     (Rust-style `offset_from` element count is safer; C-style byte diff is
     simpler; document). Add methods/intrinsics `ptr_add_bytes`,
     `ptr_diff_bytes` for clarity.
   - bitwise/arithmetic on pointer addresses via `as usize`/`Int` casts.
   - Keep ordinary integer `+`/`-` unchanged; do not overload ambiguously.
2. **NIR:** represent pointer values as pointer-typed SSA values where the
   backend supports them; add `PtrAdd(base, byte_or_elem_offset)` and
   `PtrDiff`; ensure Cranelift uses `iadd` on pointer type or `i64` with
   explicit `uextend`/`sextend` and LLVM uses `getelementptr`/`ptrtoint`.
   Define **provenance**: pointer arithmetic preserves provenance of base;
   pointer-to-int loses provenance unless trackable; integer-to-pointer
   creates a pointer with exposed provenance. On current Cranelift/LLVM, a
   stable `ptrtoint` → `inttoptr` round-trip must produce the same address for
   equality and dereference; add a backend test that also works after
   optimization. Do not let `null`/address 0 or aligned offsets fold
   incorrectly.
3. **Codegen:** implement pointer casts using `bitcast` only between
   pointer-sized integer and pointer; never truncate silently on 32-bit
   targets—reject mismatched widths. For `unsafe` pointer indexing, lower
   `p[i]` as `ptr_add(p, i * sizeof(T))` then load/store with alignment 1 when
   alignment is unknown, or natural alignment when proven. Add tests for
   `alignof`/`sizeof` on pointers, structs, arrays, nested fields.
4. **Runtime-facing intrinsics:** raw `load<T>(*const T)`, `store<T>(*mut T,
   T)` / `load_unaligned` / `store_unaligned` if typed pointer dereference
   cannot express unaligned buffers; `offset_of` for struct fields and
   `container_of`-style pointer arithmetic (needed by intrusive lists and
   Win32 `WNDPROC` user data patterns).
5. **Acceptance:** pointer arithmetic/round-trip probes compile and run at
   `-O0` and `-O2`; pointer equality survives `as usize as *T`; raw buffer
   copy/fill works; all existing pointer tests remain green.

### G3. Complete C ABI and OS FFI

**Current state.** `compiler/src/backends/mod.rs` defines C ABI spellings and
runtime imports; aggregate values are rejected. `driver.rs` explicitly errors
on unsupported C ABI signatures and says “aggregate values must use
`Ptr<T>`.” `#[repr(C)]` structs exist, but fields are restricted to C-ABI
scalars/pointers and the 64-bit layout rules; there are no unions, packed
structs, explicit alignment attributes, `repr(C)` enums with specified
integer tags, extern global variables, or C callbacks crossing with aggregate
parameters. Win32 APIs frequently use:

- by-value `RECT`, `POINT`, `SIZE`, `MSG`, `WNDCLASSEXW`, `PAINTSTRUCT`,
  `BITMAPINFOHEADER`, `XFORM`, `LOGFONTW`, `HDC`/`HWND`/`HANDLE` pointer-sized
  handles;
- unions inside structs (`INPUT`, `LARGE_INTEGER`, message parameter unions);
- structs with pointer fields and callback function pointers
  (`WNDPROC`, `WNDENUMPROC`, timer callbacks, GDI+ callbacks);
- `extern` variable imports or callbacks into the runtime;
- `__stdcall` on 32-bit (not needed for Windows x64, but metadata should
  support `system`/`cdecl`/`stdcall` when x86/Unix arrives);
- string APIs are `const wchar_t*`/`char*`, so runtime uses `u16` raw buffers
  and converts to/from its UTF-8 string representation.

**Why the runtime needs it.** Calling Win32/GDI+/WinSock requires exact struct
layouts and ABI classification. “Use `Ptr<T>` and pass a pointer to a local”
works for a few calls but not for callback signatures, by-value struct returns
(e.g., `GetWindowRect` style wrappers), or macros; forcing pointer-passing
everywhere is brittle and can break ABI compatibility with third-party
callbacks. Unions are mandatory for `INPUT`, `MSG`/`WPARAM` handling, and
several GDI/GDI+ structs; packed/aligned structs appear in file formats and
some OS structures.

**How to add.**

1. **Type system/layout:**
   - Add `union` declarations with C-compatible layout, and `#[repr(C)]`
     enum with explicit integer tag (`#[repr(C)] enum X: u32` or equivalent),
     plus field-order guarantees. Reject untagged enums across C ABI.
   - Add layout attributes: `#[repr(packed)]` / `#[repr(packed(N))]`,
     `#[repr(align(N))]` or `alignas`-equivalent, and `#[repr(C)]` on unions.
     Compute size/alignment/field offsets in one shared target layout module
     used by typechecker, Cranelift, LLVM, and const `sizeof`/`offset_of`.
   - Support zero-sized/empty structs only if required; otherwise reject in
     C ABI with diagnostics. Define padding bytes as zeroed or unspecified;
     zero-initialize locals/aggregates to avoid leaking stack data.
   - Support `#[link(name = "...")]` on functions already; extend to
     `extern` blocks/globals and library metadata (`kind = "dll"` / import
     library). Add raw-dynamic loading optional (`LoadLibraryW` /
     `GetProcAddress`) for plugins; not needed for fixed OS DLLs.
2. **C ABI classification (both backends):**
   - Implement a shared `c_abi` module that classifies types into SysV
     x86_64 / Windows x64 rules. For Windows x64: integers/pointers in
     registers, structs of size 1/2/4/8 returned in RAX, larger structs passed
     by hidden pointer (caller-allocated return slot, pointer as first arg);
     floats/doubles in XMM0-3; **no** mixed vector classification required
     initially beyond Win64 rules; reject unsupported cases with explicit
     errors. For SysV later: INTEGER/SSE classes, hidden sret pointer, stack
     passing for >16 bytes. This must be implemented once in a shared ABI
     crate/module and consumed by both Cranelift and LLVM backends, not ad hoc
     per backend.
   - Allow aggregate C ABI types in `extern "C" fn` imports/exports (including
     nested structs/unions and fixed arrays) using the classifier; update
     `is_c_abi_import_type`/export checks and `Signature` lowering. Keep
     `String` as opaque runtime pointer only; do not pass managed `String`
     across C ABI as `char*`.
   - Function pointer types (`CFunction`, raw `fn` pointers with `extern "C"`)
     need stable calling convention and address-of-function lowering across
     indirect calls, including passing callbacks into Win32 APIs. Existing
     `CFunction` accepts only C-ABI scalar params/returns; broaden once
     aggregates/pointers are supported. Add `extern "system"`/`extern "stdcall"`
     aliases (on x64 `system` is C ABI; on x86 map to stdcall) for Windows
     APIs.
   - Support C variadic functions only if needed (`wsprintfW`, `swprintf`).
     Prefer avoiding them via `snprintf`-like fixed wrappers or implement a
     narrow `extern "C" fn(..., ...)` feature with explicit ABI rules.
     Document as P2 unless a required API is variadic.
3. **Extern statics/globals:** add `extern "C" { static NAME: T; }` or
   `static NAME: T = ...` with `#[link_section]`; compile-time address
   lowering (`SymbolAddr`) and codegen relocation. Needed for callback context
   patterns, some Win32 globals/imports, and future direct statics.
4. **Tests:** an ABI torture suite written in C? Since no C toolchain in SDK,
   keep test fixtures pre-generated with expected layouts/assembly/ABI behavior
   or use a separate dev-only MSVC test harness in CI. At minimum, test
   layout `sizeof`/`alignof`/offsets, by-value struct calls (internal and
   against kernel32/user32 functions like `GetClientRect`, `CreateRectRgn`,
   GDI+ calls), callbacks invoked by the OS (window procedure), unions, packed
   structs, and extern globals.

### G4. Real statics, zero-initialized data, TLS, constant data

**Current state.** `static`/`static mut` are compiled as runtime calls:
`noctivue_rt_static_load(id)` / `noctivue_rt_static_store(id, value)`, backed
by `STATIC_VALUES: OnceLock<Mutex<HashMap<u64, u64>>>`. The IDs are assigned by
the compiler and the storage lives in a global locked map. There is no real
data/BSS emission, no thread-local storage, no const-data section for lookup
tables, and no distinction between immutable constant data and mutable static
storage. No global constructors/initializers (and we should avoid them).

**Why the runtime needs it.** Runtime tables (error strings, Win32 class names,
UTF-16 literals), global allocator state, handle tables, and per-thread scratch
state should be real memory with static addresses, not hash-map lookups behind
a mutex. Every `static_load`/`static_store` in compiled code also pays a lock
and hash lookup; Win32 callbacks and GUI state need thread-local/global
storage. Constant lookup tables for UTF-8/UTF-16 conversion, hashing, and
graphics should live in read-only data.

**How to add.**

1. **Syntax/semantics:** keep `const` as compile-time constants (add const
   eval/`sizeof`/`alignof`/`offset_of` evaluation as needed). Define:
   - `static NAME: T = CONST;` immutable with static storage (allow interior
     mutation only via unsafe pointer/atomics);
   - `static mut NAME: T = CONST;` mutable global; require `unsafe` to access
     or allow direct access with documented rules (current language allows
     direct; keep compatibility but consider requiring unsafe for runtime
     profile);
   - `#[thread_local]` / `thread_local!`-like attribute for TLS; or provide
     explicit `tls_get` intrinsic accessed by compiler. A simple attribute
     `#[thread_local] static mut X: T = ...;` is enough.
   - `#[link_section("...")]` optional for custom sections/read-only data.
   Values must be compile-time constants (integers, floats, bools, chars,
   null/function pointers, aggregate constants); reject runtime initializers or
   implement explicit `runtime_init` for dynamic state.
2. **NIR/backend:** add `Global`/`Static` module items with name, type,
   linkage, mutability, section, initializer bytes/relocations, TLS flag, and
   alignment. Cranelift can emit data objects via `cranelift-object`
   (`ObjectModule::declare_data`/`define_data` with writable/readonly/TLS
   flags and relocations for pointer/function initializers); LLVM emits
   `@global`/`thread_local` with address space/section/alignment. Lower
   `static_load`/`store` to direct global addresses + loads/stores; preserve
   runtime map fallback only for hosted ABI compatibility if old objects still
   exist.
3. **ABI with runtime:** if old generated objects call
   `noctivue_rt_static_load(id)`, keep those exports working, but new
   compiled code should not use them. The compiler can emit a metadata table
   mapping IDs to static addresses for compatibility, or simply bypass the
   runtime for statics in new compilation. This removes mutex/hash overhead
   immediately.
4. **TLS:** emit OS TLS (PE `.tls` directory, `_tls_index`/TLS callback or
   static TLS) on Windows x64; on ELF use `.tbss`/`.tdata` and TLS relocations;
   or initially use Win32 `TlsAlloc`/`TlsGetValue`/`TlsSetValue` inside runtime
   for per-thread state, with a small fixed array of slots. OS TLS emission is
   more efficient but requires linker support; `TlsAlloc` via FFI is a valid
   bootstrap step and should be tracked as a P1 optimization. Language-level
   `#[thread_local]` can initially lower to runtime TLS slot calls, then to
   native TLS when the linker supports it.
5. **Tests:** zero-initialized BSS is actually zero, initialized data persists,
   mutable statics work across function calls, thread-local values are isolated
   between threads, read-only data section is not writable, pointer relocations
   in static tables work after relocation.

### G5. Atomics, volatile access, fences, threads, synchronization

**Current state.** No atomics, volatile loads/stores, memory fences, thread
spawn/join primitives, mutexes/condvars, or language-level concurrency
(`status.md` says conditions/operations are sequential; reserved async/task/
spawn words have no working syntax). The Rust runtime uses
`std::sync::{Mutex, OnceLock, Arc}`, `AtomicUsize`, etc., and OS threads/event
loop internally. The `stdlib/packages` `atomic-operations`, `mutex`,
`async-core`, `cancellation`, etc. are semantic models without real hardware
atomics or wait queues.

**Why the runtime needs it.** Even a single-threaded core needs:

- a once-initialization guard;
- refcount for ARC/handles (atomic if cross-thread; non-atomic if documented
  single-thread, but still want debug assertions);
- panic/abort coordination and allocator locks;
- window/message registries shared between the UI thread and worker/Node
  threads (current runtime uses `Mutex`/`OnceLock`/`thread_local`).

A GUI/runtime with timers, background workers, or Node bridge inevitably needs
synchronization. Without language support, every lock/atomic would be an
opaque OS FFI call or a huge C shim, losing the “written in Noctivue” goal and
performance.

**How to add.**

1. **Memory model intrinsics in NIR:** add explicit load/store memory flags
   (`volatile`, alignment, atomic ordering: Relaxed/Acquire/Release/AcqRel/
   SeqCst), `AtomicLoad`, `AtomicStore`, `AtomicRmw` (Add/Sub/And/Or/Xor/Xchg/
   Min/Max/Nand if needed), `AtomicCas` (compare_exchange strong/weak),
   `Fence`. Expose surface either as builtins (`atomic_load`,
   `atomic_compare_exchange`, `fence`) or methods on raw pointer/`Atomic`
   wrapper types; for runtime kernel, builtins are simpler and don't require
   type-system machinery. Provide `volatile_load<T>`/`volatile_store<T>` for
   MMIO-like or OS-shared memory where compiler reordering/elimination is not
   allowed.
2. **Backends:** lower to Cranelift atomic instructions (`atomic_load`,
   `atomic_store`, `atomic_rmw`, `atomic_cas`, `fence`) and LLVM atomics with
   exact ordering. Reject unsupported widths/orderings; test x86-64 mappings
   (e.g., seq_cst store is `xchg`/lock; relaxed load plain). Add compile-time
   alignment checks; unaligned atomics must trap or be rejected.
3. **Threads/synchronization primitives:** do not bake pthread/Win32 mutexes
   into the language first. Provide:
   - thread-local storage (G4) and `TlsAlloc` fallback;
   - a small runtime synchronization library in Noctivue using atomics + Win32
     `WaitOnAddress`/`WakeByAddressSingle` (Windows 8+) or `CreateEventW`/
     `WaitForSingleObject` for futex-like wait/wake; implement spin-then-wait
     mutex, RW lock, once, condvar, semaphore.
   - Optional language-level `spawn`/`join` or OS wrapper callable via FFI.
     For runtime bootstrap, calling `CreateThread`/`WaitForSingleObject` via
     `extern "C"` is enough; a `thread` stdlib package should wrap it later.
4. **Atomic types/ABI:** `AtomicU32`/`AtomicU64`/`AtomicBool`/`AtomicPtr<T>`
   could be library structs wrapping aligned integers or built-in types. The
   runtime only needs raw pointer/intrinsics; public packages can supply typed
   wrappers after bootstrap.
5. **Validation:** multithreaded stress tests (fetch-add, CAS loop, mutex
   contention, once initialization), litmus-style ordering tests where
   feasible, and Windows x64 codegen inspection for lock-prefixed instructions.
   Document the thread-safety contract of every runtime handle/global.

### G6. Entry, exports, exit codes, argv/environment, subsystem, and target selection

**Current state.** Source-level `main` becomes exported `noctivue_main` with
signature `() -> ()` regardless of the declared return type
(`compiler/src/backends/cranelift/driver.rs`). The generated Cargo shim calls
it and exits 0. `main` with parameters is rejected on the native path; there is
no argv story. There is no way to choose Windows console vs GUI subsystem, no
custom entry point, no export-name/linkage attributes beyond
`extern "C" export fn`, and no target/platform conditional compilation.
`trial/findings1.md`'s claim that exit codes propagate is stale relative to
current `driver.rs` and `cmd_build.rs`.

**Why the runtime needs it.**

- A Windows GUI application must link with the Windows subsystem (no console
  window); a CLI app uses the console subsystem. The entry stub and PE header
  must agree.
- Direct linking without CRT needs the toolchain to choose the entry symbol and
  call `ExitProcess`/return with the correct status.
- The runtime's Node bridge, file/asset lookup, GUI startup, and any future
  `args()`/env support need process command line, executable path, current
  directory, and environment entries.
- One runtime source tree must compile platform-specific modules only for the
  intended target (Windows x64 first, other platforms later) without dangling
  references.

**How to add.**

1. **Define `main` semantics once across interpreter, VM, and native.** Pick
   either `main() -> Int` (return value is process exit status) or keep
   `main() -> Unit` and add an explicit `exit(code)` API; update all three
   execution paths and docs together. For direct entry, generate a small
   Noctivue or compiler-emitted entry stub:
   - console: PE entry `noctivue_entry` calls `noctivue_main`, then
     `ExitProcess(exit_code)`;
   - windows GUI: entry calls the same logic under the Windows subsystem, with
     no console attached; if `main` isn't defined or returns Unit, use code 0.
   Ensure `noctivue_main` symbol name/signature matches the object and ABI
   manifest. Do not rely on a C `main`.
2. **Exports and linkage attributes:** add `#[no_mangle]`, `#[export_name =
   "..."]`, `#[link_name = "..."]` (for imports when the source name differs
   from the DLL export), `#[link_section("...")]`, and optional `#[used]`.
   `extern "C" export fn` already covers ordinary exports; these attributes
   make callback/entry/import naming predictable. Update parser, typechecker,
   NIR symbol metadata, and both codegen backends.
3. **argv/environment/cwd:** add a runtime/OS layer in the entry stub that
   retrieves Unicode command line/environment (`GetCommandLineW`,
   `CommandLineToArgvW` from shell32 or local parser, `GetEnvironmentStringsW`,
   `GetModuleFileNameW`, `GetCurrentDirectoryW`) and stores them for runtime
   functions. Decide language surface separately: `args()`/`env_get`/`env_vars`
   can be new runtime imports (ABI v2) or stdlib wrappers over a small runtime
   API. The current Rust runtime only implements `env_set`; it has no
   enumeration/args/cwd/remove, which is a runtime feature gap as well as a
   packaging gap.
4. **Subsystem/linker options:** expose `noct build --subsystem console|windows`
   or a manifest/package setting (prefer package metadata plus CLI override).
   The direct linker emits PE Optional Header Subsystem accordingly and uses
   the proper entry point. Add `/DYNAMICBASE`, `/NXCOMPAT`, `/HIGHENTROPYVA`,
   `/GUARD:CF` (if compiler supports it; otherwise document off), stack reserve
   settings, and reproducible timestamp/checksum behavior. For debugging, emit
   PDB or map file behind `--debug`/`--map`.
5. **Target contract:** formalize `--target x86_64-pc-windows-msvc` as the
   1.0.0 hosted target; keep the existing freestanding target separate. Add
   target metadata (pointer width, endianness, object format COFF, ABI
   classifier, DLL import mechanism, TLS model). Compiler/backend and runtime
   build script must both consult the same target description.
6. **Conditional compilation:** add a target-config pass before name
   resolution:
   ```text
   #[cfg(target_os = "windows")]
   import platform::windows
   ```
   or an equivalent `when` syntax. Support `target_os`, `target_arch`,
   `target_family`, `pointer_width`, plus package features/`--feature`.
   Inactive items and imports are discarded early so platform-specific externs
   do not fail typecheck or leak into link metadata. Also expose compile-time
   constants (`IS_WINDOWS`, `POINTER_BITS`, `ENDIAN_LITTLE`) for const
   evaluation. The runtime manifest defines feature sets per target; the
   build script compiles only matching modules.
7. **Tests:** main exit code 0/1/other on native/interpreter/VM; `--subsystem
   windows` PE header check and no console behavior; argv/env/Unicode round
   trips; cfg builds for multiple feature combinations; exported callback name
   test.

### G7. Object model, sections, archives, selective imports, and linking

**Current state.** `noct build` emits one COFF object for the program, then
delegates all runtime/object linking to Cargo + rustc + MSVC `link.exe`. The
compiler's hosted mode declares all 43 `RUNTIME_IMPORTS` rows unconditionally; the
Rust staticlib is forced to retain every rooted runtime symbol. There is no
SDK-side object/archive format for a Noctivue runtime, no linker invocation
owned by `noct`, no import-library generation or metadata collection beyond
`#[link]`, and no per-function section/COMDAT emission policy. The freestanding
path emits a bare `x86_64-unknown-none` ELF object and rejects most programs.

**Why the runtime needs it.** Direct linking without Cargo requires `noct` to
own: compiling runtime modules to COFF objects, grouping optional code so
unused GUI/network/foreign pieces are not pulled in, declaring and resolving
DLL imports, choosing entry/subsystem, and producing a runnable PE. This is the
technical core of eliminating the >1 GB toolchain footprint.

**How to add.**

1. **Per-function sections / COMDAT:** compile runtime functions so the linker
   can garbage-collect each independently:
   - Prefer COFF COMDAT functions with unique section names (`.text$<name>`)
     and selection `any`/no-duplicate; Cranelift supports COMDAT/section
     configuration on function declarations or can emit one object per
     function group in v1.
   - Data objects that contain pointers need relocations; place read-only
     tables in `.rdata` and mutable state in `.data`/`.bss`.
   - For `lld-link`, `/OPT:REF` removes unreferenced COMDATs; verify no
     rooting statics are emitted for the Noctivue runtime.
   - For a custom linker, implement the same COMDAT/GC reachability pass.
2. **Archive/container format:** build the runtime as COFF objects plus
   selective archives:
   - mandatory `core` objects implementing the 43 ABI imports and entry/shims;
   - optional `gui`, `net`, `foreign`, `a11y`, etc. archive members or separate
     archives; link only when a symbol is referenced (standard COFF `.lib`
     archive extraction, or a Noctivue-defined deterministic archive container
     if the custom linker owns resolution).
   - Ship an object/archive per target (Windows x64 COFF for 1.0.0), not
     source, if the compiler in the SDK is version-matched. Also ship source
     for auditing/rebuilding if licensing/support requires; rebuilding requires
     only `noct`, not Cargo. Keep an ABI/compiler version tag so stale runtime
     objects are rejected loudly.
3. **Import metadata and resolution:** define the canonical import model:
   - `#[link(name = "kernel32")]` (and extern blocks) records DLL name +
     exported symbol name + calling convention in NIR/object metadata.
   - Emit `.drectve` COFF directives and/or a sidecar `.noct-imports` manifest
     consumed by `noct build`.
   - With `lld-link`: generate minimal COFF import libraries for the fixed
     DLL set at SDK build time (using a small generator or dev-time
     `llvm-dlltool`/`llvm-lib`; do not require Windows SDK `.lib` files at
     runtime). Pass them to `lld-link`. Verify import thunks resolve Windows
     x64 names without decoration.
   - With a custom PE writer: synthesize Import Directory/Import Address Table
     entries directly from symbol→DLL metadata; no import libraries needed.
   - Reject imports from libraries not in the allowlist for the 1.0.0 target
     unless the user explicitly supplies a library path/linker argument; this
     keeps the SDK footprint and security surface auditable.
4. **Linker invocation surface in `noct`:** add an internal link driver used
   by `noct build`:
   - inputs: program `.obj`, mandatory runtime archive/objects, optional
     archives, user objects/static libs, entry symbol, subsystem, output path;
   - flags: `/ENTRY:noctivue_entry`, `/SUBSYSTEM:CONSOLE|WINDOWS`,
     `/NODEFAULTLIB`, `/OPT:REF`, `/OPT:ICF` (safe identical COMDAT folding),
     `/DYNAMICBASE`, `/NXCOMPAT`, `/HIGHENTROPYVA`, `/DEBUG` or map generation,
     deterministic build flags;
   - output: PE executable plus optional `.pdb`/`.map`; propagate linker
     stdout/stderr with useful source/context errors; verify no CRT/default
     library pulled in; fail if unresolved symbols remain.
   - Keep `NOCT_RUNTIME_NATIVE` override for development/ABI tests, but it
     points at runtime object/archive/manifest, not a Rust source tree.
5. **Builtins/unresolved-symbol audit:** add a post-build check (and test)
   that lists every import from the executable and rejects unexpected CRT or
   compiler-rt symbols (`memcpy`, `memset`, `_chkstk`, `__security_cookie`,
   `__C_specific_handler`, etc.). Audit Cranelift/LLVM lowering for explicit
   libcalls: aggregate copies, integer division/remainder, float formatting,
   stack probes, overflow checks, dynamic stack allocation. Either lower them
   inline, call runtime-provided Noctivue functions (respecting freestanding
   profile), or disable the triggering operations with diagnostics.
6. **Symbol visibility/duplicates:** define internal vs exported symbols;
   runtime helper symbols should be hidden/local where possible to avoid
   collisions with user `extern` exports. Check for duplicate definitions
   between program and runtime (`noctivue_main`, runtime exports) and report
   clear errors. For DLL creation (future) support export tables and relocs;
   1.0.0 only needs executable output.
7. **COFF/PE correctness details for the custom linker path:** AMD64 relocations
   (`ADDR64`, `REL32`, `REL32_1..5`, `SECREL`, `SECTION`, `ADDR32NB`), base
   relocations (`.reloc`), exception `.pdata`/`.xdata` (or a tested no-unwind
   mode), load config/CFG optional, stack reserve/commit, section alignment,
   import directory/IAT, TLS directory if native TLS is used, subsystem/entry,
   DOS/NT headers, checksum (0 allowed), reproducible timestamp. This is a
   meaningful project; stage it behind the `lld-link` path for 1.0.0.
8. **Tests:** link a minimal program with all 43 imports still present but no
   GUI imports; verify unused optional runtime members are absent from map;
   inspect imports of a hello-world binary (only kernel32 functions actually
   used); run a GUI-symbol program only when GUI archive is linked; deterministic
   build hashes; symbol conflict/undefined import diagnostics; no CRT symbols.

### G8. Raw slices, memory intrinsics, allocator ergonomics, and nullable pointers

**Current state.** The language has managed `String`, `[T]` lists, `[T; N]`
fixed arrays, raw pointers, `sizeof`/`alignof`, and `unsafe` derefs, but no
first-class slice/span value (`*T + len`), no documented raw-buffer bulk
operations, no `offset_of`, no `memcpy`/`memset` intrinsics, and no explicit
allocator interface. Raw pointer indexing is not in the verified language
surface. `stdlib/collections/list.nv` notes growth helpers depend on an
interpreter/typecheck builtin (`list_append_builtin`) with no native backend
implementation, and `stdlib/io/stdin.nv`/`stderr.nv` report unavailable I/O.
`stdlib/strings/ffi.nv` is a small prototype that calls `calloc`/`free`/
`alloc_string` names, not a runtime kernel abstraction.

**Why the runtime needs it.** A runtime core cannot allocate managed lists to
implement lists/strings. It needs `(pointer, length)` spans everywhere:
UTF-8 and UTF-16 buffers, string/list headers, handle tables, Win32 buffers,
file reads, window titles, clipboard/IME text, and pointer-relocation tables.
It also needs predictable bulk copy/fill/compare that does not recursively call
the runtime or libc. Nullable pointers occur pervasively in Win32 (`HWND` null,
optional out pointers, `WNDCLASSEXW.hInstance` etc.); `Option<Ptr<T>>` may not
have a guaranteed null-pointer niche in ABI.

**How to add.**

1. **Slice type:** add a raw slice/span type, e.g. `slice<T>`
   (`{ ptr: *mut T, len: Int }`) or `raw_slice<T>`/`Span<T>` in a kernel
   module. Decide whether it is a built-in type with guaranteed ABI layout
   (two pointer-sized words: ptr + len) or a library struct; built-in helps
   indexing/bounds/ABI but is more compiler work. Minimum v1: a library struct
   with explicit `ptr`/`len`, `as_ptr`, `len`, `get_unchecked`, `slice_unchecked`,
   `copy_from`, plus compiler intrinsics for bulk memory. Provide `from_raw_parts`
   and `as_slice` only in `unsafe`. For C ABI, define `slice<T>` as non-FFI
   (pass pointer+len as two args) or `#[repr(C)] { ptr, len }` if needed.
2. **Raw memory intrinsics:** add NIR/backend intrinsics `memcpy`
   (`copy_nonoverlapping`), `memmove` (`copy`), `memset`, `memcmp`, with
   alignment-unknown semantics; lower to Cranelift/LLVM memory ops or inline
   loops. Expose typed `load_unaligned`/`store_unaligned` and `volatile_copy`
   if needed. Decide whether compiler-generated aggregate copies use these
   inline ops; never depend on libc `memcpy` in the runtime.
3. **Pointer syntax/ergonomics:** support `p[i]` raw pointer indexing (with
   explicit unsafe and no implicit bounds check), `ptr::add/sub/offset_from`,
   `ptr::null()`/`is_null()`, `cast<T>()`, `read`/`write` with alignment
   requirements, and `offset_of!(Type, field)` (compile-time constant).
   Allow `*const T` / `*mut T` casts between pointer types with unsafe.
4. **Nullable pointers:** keep `Option<Ptr<T>>` but either guarantee niche
   layout (null = None, non-null = Some) in target layout or make it explicit
   via a `NullablePtr<T>` wrapper in the kernel. For OS FFI, map `0`/null to
   `None` at the boundary; never rely on unspecified enum layout across C ABI.
   Document that `Option<*T>` is not C-ABI unless explicitly `repr(C)`/niche
   layout is implemented and tested.
5. **Allocator interface:** kernel exposes raw functions (implemented in
   Noctivue): `mem_alloc(size, align) -> *mut u8`, `mem_realloc`,
   `mem_free`, plus arena/bump allocator helpers and alignment utilities.
   Managed ABI layer maps `noctivue_rt_alloc` and string/list allocation onto
   these. No language-level allocator/generic needed for v1; explicit
   functions keep ABI and behavior clear. Future `allocator` interfaces can be
   library-level once generic traits/impls improve.
6. **Strings:** kernel uses `*u8` + byte length; UTF-16 is `*u16` + code-unit
   count for Win32 `W` APIs. Implement conversion, length, comparison,
   concatenation directly in raw buffers. `String` header layout from
   `RUNTIME_ABI.md` is built manually.
7. **Tests:** slice boundary tests, copy/fill/compare over unaligned buffers,
   `offset_of` equals runtime C layout, null/non-null round-trip, allocator
   alignment stress, and a no-libc-symbol check on generated runtime objects.

### G9. Remaining C layout and scalar ABI details

**Current state.** `#[repr(C)]` exists but limited to scalar/pointer fields
and 64-bit layout; no unions, bitfields, packed/aligned controls, explicit
C enum representation, or documented `Bool`/`Char` C ABI sizes. There is no
`i128`/`u128` (not needed for Windows x64 core/GUI), no pointer-sized
`usize`/`isize` alias distinct from 64-bit `Int` (fine for 64-bit 1.0.0, a
portability issue later), and no struct-return ABI classification (part of
G3). `extern` globals/function pointers need layout/ABI completeness.

**Why the runtime needs it.** Win32/GDI+ calls overwhelmingly use `#[repr(C)]`
structs and pointer-sized handles; unions are required for `INPUT` and some
message/parameter structures. Bitfields are rarer in the minimal GUI surface
but occur in Windows headers and need either support or an explicit documented
workaround (pass a pointer to a manually packed struct/byte buffer) if a
required API has them. `wchar_t` on Windows is 16-bit, while Noctivue `Char` is
a Unicode scalar value (32-bit); the runtime must use `u16` buffers, not C
`wchar_t = Char`. `Bool` across C ABI must be a defined byte-width integer, not
an arbitrary register value.

**How to add.**

1. Use the shared layout module from G3 to compute all `repr(C)` structs,
   unions, arrays, and enums; expose `sizeof`/`alignof`/`offset_of` at compile
   time. Define `Bool` C ABI as one byte (`u8`), `Char` as 4 bytes (Rust-like
   scalar) and *do not* use it for Windows `wchar_t`; use `u16`. Document and
   test.
2. Add union syntax `union U:` (fields overlay at offset 0) with `repr(C)`;
   reads/writes require unsafe or a tagged accessor pattern; layout is max
   size/alignment of variants. Add `#[repr(packed)]`/`#[repr(align(N))]`.
3. Add bitfield fields if required by target APIs: `field: UInt32 : 3` syntax,
   target packing rules (MSVC allocation-unit rules vs C), lowering masks and
   shifts, reject non-portable widths/overlaps. If deferred, document manual
   byte/word packing and ensure the minimal GUI surface does not need bitfields
   (audit every imported Win32 API signature before 1.0).
4. Add `repr(C)` enum with explicit integer tag if needed for callbacks/error
   codes; or simply use integer constants/typedef-like wrappers for Win32
   constants (no language enum required at FFI boundary). Most Win32/GDI+
   constants are integers; avoid unnecessary enum ABI work in v1.
5. Add pointer-sized integer types (`Usize`/`Isize`) or define `Int` as
   pointer-sized? Today `Int` is 64-bit; on 64-bit Windows it matches pointers,
   but Linux 32-bit/other targets would mismatch. Defer to portability phase;
   for runtime 1.0.0 use `u64`/`usize`-aware aliases and static assertions.

### G10. Target/platform conditional compilation and feature selection

**Current state.** One source tree compiles for the host; platform-specific
runtime files are selected in Rust with `#[cfg(...)]` and Cargo features.
Noctivue has no documented `#[cfg]`, `when`, or feature syntax and no
target-aware module gating. The runtime source would otherwise need manual
per-platform build manifests and stub modules for every other platform, with
dangling imports/type errors.

**Why the runtime needs it.** A rewritten runtime shares kernel/ABI code across
platforms while Windows/GUI/Unix/Android/Wasm modules differ. Optional Skia,
accessibility, foreign runtime, networking, and GUI features should not compile
or link unless enabled. The 1.0.0 SDK may ship only Windows x64 objects, but
the source and compiler should not be a Windows-only fork.

**How to add.**

1. Implement a **configuration pre-pass** on the AST/module graph: evaluate
   `#[cfg(...)]`/features against target metadata and CLI flags before name
   resolution and typechecking. Support attributes on modules, imports, items,
   fields/impls, and maybe statements; for v1 module/item/import level is
   enough. Syntax can mirror Rust (`#[cfg(target_os = "windows")]`,
   `#[cfg(feature = "accesskit")]`, `all/any/not`) or use a simpler `when`
   construct; Rust-style attributes fit the existing attribute parser.
2. Add target metadata to compiler options and manifest: `target_os`,
   `target_arch`, `target_family`, `pointer_width`, `endian`, `object_format`.
   Expose const values for `if` in const contexts if desired.
3. Add package features in `nestpkg.nvpm`/manifest and `noct build --feature`;
   resolve features at package-graph load; reject unknown features; record
   enabled features in ABI/runtime build metadata. Features affect both
   compile-time cfg and which runtime archive members/import libraries are
   linked.
4. Build script compiles each target/module set with matching cfg; runtime
   packager builds per-target objects. Add tests that compile both active and
   inactive platform stubs and verify no inactive imports leak into object
   metadata.

### G11. Longer-term language ergonomics (not core blockers)

These gaps make a large runtime more pleasant and safer, but should not block
the core rewrite:

- **Generic `impl` blocks / inherent methods / trait objects.** Current docs
  say inherent `impl Type:` methods do not resolve, generic impls are not part
  of the working surface, and trait calls resolve statically with ambiguity
  limits. A runtime can use concrete structs, free functions, and manual
  vtable structs/function pointers. If added later: implement method lookup for
  inherent impls in typechecker; generic impl monomorphization in NIR; trait
  objects as `{data_ptr, vtable_ptr}` fat pointers with object-safety checks
  and vtable emission in codegen. Keep manual dispatch in kernel hot paths
  regardless.
- **Closures:** capture by value only; shared mutable captures and typed
  closure params are unsupported. Runtime callbacks use named functions +
  context pointers (Win32 `LPARAM`/GWLP_USERDATA), which works without
  closures. Add closure environments/boxed captures only as library
  ergonomics; not needed for ABI.
- **Enums/unions:** payload enums are move-only; for runtime/OS structs, use
  `repr(C)` structs/unions as above. Generic enums/`Option`/`Result` work for
  kernel-level error handling if they lower without runtime helpers; verify
  `?` and `match` in RuntimeFree.
- **Error handling/panic:** `Result`/`?`/`match` already work; add explicit
  abort/panic intrinsics for runtime-free code. Consider a `no_panic` check
  (compile-time error on implicit traps/panics) for the kernel layer; traps for
  divide-by-zero/overflow are explicit at boundary.
- **Const evaluation:** ensure const initializers can include `sizeof`,
  `alignof`, `offset_of`, integer arithmetic/bit ops, null/function addresses,
  string/byte-array literals (or raw byte arrays). Needed for static tables and
  layout assertions.
- **Visibility/modules:** ensure module-private helpers, `pub`/export control,
  internal symbol naming (avoid collisions), and package-relative imports are
  solid for a multi-module runtime. Current module/import syntax works for
  stdlib, but symbol export internals need review.

### G12. Freestanding/syscall/unwind requirements by platform

**Current state.** Freestanding emits only a bare `x86_64-unknown-none` ELF
object with a narrow scalar subset and no externs; there is no syscall
intrinsic, inline assembly, OS entry startup, TLS setup, or Mach-O/PE
freestanding emission. Hosted Windows currently depends on Cargo/MSVC and the
Rust runtime.

**Why it matters.** For 1.0.0 on Windows x64, no syscall/asm work is needed:
call Win32 DLL APIs directly and use PE/COFF. For parity on Linux/macOS/Android
later, a Noctivue runtime must either call OS libc/library APIs (simpler but
reintroduces a dependency on system libraries, which is normal on Unix but
conflicts with “no CRT” purity) or issue syscalls with compiler intrinsics and
provide startup/TLS.

**How to add later.**

1. **Compiler syscall/TLS intrinsics:** add target-specific builtins
   (`syscall(nr, a1..a6) -> isize` lowered to the `syscall` instruction on
   Linux x86_64; `thread_pointer()`/`set_thread_pointer`; `trap`; `breakpoint`).
   General inline assembly is not required for a Windows 1.0.0 target; if
   desired later, implement parser/constraints/codegen, but prefer intrinsics
   for auditable runtime primitives.
2. **Linux x86_64 bootstrap:** emit ELF executable/PIE with `_start` entry,
   parse `argc/argv/envp` from the initial stack, set up a minimal TLS block
   (arch_prctl `ARCH_SET_FS` or FS base syscall) if TLS is used, implement
   syscalls for write/exit/mmap/munmap/mprotect/futex/clock_gettime/openat/
   read/close/getrandom/socket family as needed. No libc symbol dependency;
   test with an empty initramfs/container or static binary on a distribution.
3. **macOS:** direct syscalls are not a stable supported ABI; linking
   `libSystem`/dyld symbols is the practical path, with Mach-O object emission,
   code signing/notarization, and GUI application bundle/event loop
   requirements. Defer beyond 1.0.0.
4. **Android/Wasm:** Android NDK/JNI/liblog/native activity and Wasm imports;
   defer, keep adapters isolated. Existing `runtime-native` WASM feature uses
   `wasmtime`; the browser WASM proof-of-concept is separate.
5. **Unwind/SEH:** define that generated Noctivue code is non-unwinding
   (abort on panic/exception) for 1.0.0, emit `.pdata`/`.xdata` only if needed
   for debugger backtraces. If a runtime call into a Win32 API throws an SEH
   exception, the process terminates; document this and avoid needing C++
   unwinding in GUI/GDI+. Test debugger stack walking and crash behavior.

### G13. ABI manifest, layout assertions, and testing machinery

**Current state.** `trial/RUNTIME_ABI.md` is prose; `RUNTIME_IMPORTS` is a Rust
table in the compiler; `runtime-native` exports are `#[no_mangle]` Rust
functions. Drift tests exist in `runtime-native/tests/abi_contract.rs` (modified
in the current tree), but there is no single machine-readable manifest shared by
compiler, runtime, linker, CLI, and external tests. Freestanding/layout tests
are scattered and incomplete.

**Why it matters.** A self-hosted runtime adds three moving parts that can
drift: compiler lowerer ↔ runtime exports ↔ linker metadata/layout. Direct
linking failures at the symbol level are late and opaque. A generated manifest
and compile-time layout checks catch drift immediately.

**How to add.**

1. Define `runtime-abi` manifest schema (JSON or line-based) generated from
   `compiler/src/backends/cranelift/abi.rs` and verified against runtime
   object exports and `trial/RUNTIME_ABI.md`: symbol, params/returns (C ABI
   type descriptors), calling convention, required feature/module, object
   archive section, DLL imports, sizes/offsets for public data layouts (string
   header, list header, GUI structs if shared).
2. Runtime build emits metadata (or `noct` inspects object symbol tables).
   `noct build` validates manifest/compiler/runtime compatibility before link;
   `noct sdk info` can report versions and targets.
3. Add compile-time assertions (`const _: () = assert(sizeof(T) == N)` or
   `static_assert`-like) and `offset_of` tests in Noctivue runtime source.
4. Add test layers:
   - compiler unit tests for pointer/ABI/layout/codegen;
   - runtime object symbol/ABI tests (export list/signatures vs manifest);
   - self-hosted runtime tests linked directly (no Cargo) on Windows x64;
   - no-CRT/no-unexpected-import checks on linked executables;
   - differential tests comparing interpreter, VM, Rust runtime baseline, and
     Noctivue runtime outputs during migration;
   - GUI smoke tests against real windows/controls/IME/HiDPI once ported.

## 6. Dependency research: `libs/` and `stdlib/packages`

The rewrite must not assume the existing library catalogs already supply the
runtime's low-level needs. This section records what is actually implemented,
what is only a model/scaffold, and what a self-hosted runtime can reuse.

### 6.1 Inventory method

For `libs/`, every top-level package directory was inspected for files beyond
`.gitkeep`, `.nv` source files, and real implementation modules. For
`stdlib/packages`, every package README and `.nv` source tree was inspected
(77 package directories, 841 `.nv` files). For `stdlib/core`,
`stdlib/collections`, `stdlib/strings`, `stdlib/io`, `stdlib/fs`, `stdlib/net`,
and `stdlib/gui`, the module headers and implementations were inspected
directly. This is a static source audit, not a runtime test of every package.

### 6.2 `libs/` findings

**Inventory:** **1,033 top-level package directories**:

| Kind | Count | Meaning |
|---|---:|---|
| Empty | **58** | No `.nv` files at all (`.gitkeep` only or empty dir) |
| Identity scaffold | **956** | README + `nestpkg.nvpm` + `lib/api.nv` (`package_name`/`domain`/`priority`) + `lib/main.nv` barrel + identity smoke test. No API implementation. |
| Real package | **19** | `cbor`, `csv`, `data-model`, `gui`, `json`, `json-patch`, `json-path`, `json-pointer`, `json-schema`, `json5`, `msgpack`, `ndjson`, `protobuf`, `semver`, `terminal`, `toml`, `tsv`, `xml`, `yaml` |

The 19 real packages are serialization/format/utility packages, plus `gui` and
`terminal`; `data-model` is the shared dynamic value tree used by several
format packages. None of them is a systems/OS layer. In particular:

- `libs/json` is sizable (29 files, ~107 KB) but is a pure data-format
  implementation, not a runtime JSON module; `libs/gui` is examined below.
- `libs/terminal` and format packages are useful application libraries, not
  bootstrap primitives.

**Runtime-relevant `libs/` packages are scaffolds or absent.** Examples
checked directly:

| Package(s) | Status | Runtime use |
|---|---|---|
| `calling-conventions` | Identity scaffold | C ABI rules need compiler/typechecker support, not a package identity |
| `allocation-profiler` | Identity scaffold | Present only as package metadata; heap hooks must be built in runtime first |
| `linux-syscalls` | Identity scaffold | Later Unix backend research; not available |
| `virtual-memory`, `memory-protection`, `mmio` | Identity scaffolds | No mmap/protect/MMIO implementation |
| `scoped-threads`, `condition-variable`, `task-runtime`, `thread-pool`, `timeouts`, `timers` | Identity scaffolds | No threads, wait queues, timers, or scheduler |
| `file-descriptors` | Identity scaffold | No file descriptor layer |
| `http-server`, `http-client`, `http-core` | Identity scaffolds | No HTTP/socket implementation |
| `foreign-function-interface` | **Empty** (no `.nv`) | No FFI call mechanism |
| `mutex`, `tcp`, `secure-random` | **Empty** | No mutex/socket/entropy primitives |
| `udp` | **Missing directory** | No UDP package |

Many other identity-scaffold names in `libs/` are relevant in principle
(`windows-api`, `windows-handles`, `c-abi`, `bare-metal-startup`,
`no-std-support`, `posix-api`, `rw-lock`, `semaphore`, `barrier`,
`lock-free-queue`, `lock-free-stack`, `pipes`, `process-signals`,
`thread-naming`, `dynamic-libraries`, `network-interfaces`, `socket-diagnostics`,
etc.), but they are all in the 956 identity-scaffold group—there is no code to
reuse. Treat the catalog as a roadmap/naming taxonomy, not as an implemented
dependency graph.

**`libs/gui`:** contains **34 widget/UI packages** (686 files total, 560 `.nv`
files, ~2.46 MB including docs/metadata): `accessibility-tree`, `button`,
`charts-widgets`, `clipboard`, `code-editor-widget`, `data-binding`, `dialogs`,
`drag-and-drop`, `event-routing`, `file-dialogs`, `focus-management`,
`gui-testing`, `icon-system`, `input-methods`, `labels`,
`layout-constraints`, `layout-docking`, `layout-flex`, `layout-grid`, `menus`,
`notifications`, `reactive-state`, `rich-text-editor`, `style-sheets`,
`tables-and-grids`, `text-area`, `text-input`, `theme-engine`, `toolbars`,
`touch-gestures`, `typography`, `virtualized-lists`, `widget-core`,
`window-management`. Their READMEs describe renderer-free pure Noctivue models:
they intentionally avoid OS handles, renderers, and platform adapters. They are
not a replacement for the native GUI runtime; they may become reusable above a
Noctivue GUI adapter after layout/theme/widget semantics are reconciled with
`stdlib/gui`.

### 6.3 `stdlib/packages` findings

There are **77 packages** under `stdlib/packages`. Some are real pure-Noctivue
implementations, some are deterministic models of OS/concurrency capabilities,
and some are explicit capability-error wrappers. None is a native runtime
kernel.

**Real pure-Noctivue packages (usable after a managed runtime exists):**

| Package | Size | What it actually is | Runtime relevance |
|---|---:|---|---|
| `json` | 29 `.nv`, ~137 KB | Full JSON tree/parser/renderer in pure Noctivue; ordered `Field` list instead of map; values move-only | Could replace `serde_json` in the Node bridge **only after** managed runtime/lists/strings work; too heavy for kernel layer |
| `utf8` | 16 `.nv`, ~34 KB | UTF-8 helpers | Useful in managed layer; kernel still needs raw byte loops |
| `hashing` | 16 `.nv`, ~30 KB | SHA-256/FNV-1a | Hash tables/checksums in user libs; not a core runtime primitive |
| `hash-map` | 8 `.nv`, ~27 KB | Open-addressed map, **String → Int only** | Cannot serve runtime handle/statics tables (they need integer/pointer keys, generic payloads, low-level allocation) |
| `array-list` | 6 `.nv`, ~20 KB | **Int only**, value semantics returning fresh lists | Not a runtime buffer/allocator; allocates managed lists |
| `deque` | — | **Int only** | Not core |
| `hash-set` | 8 `.nv`, ~24 KB | **String only** | Not ARC/handle table |
| `path` | 11 `.nv`, ~38 KB | Lexical path manipulation only | Could help runtime fs path logic after OS wrappers exist |
| `cli-arguments` | 14 `.nv`, ~30 KB | Pure parser schema/help text | Needs argv from entry/runtime before it is usable |
| `structured-logging` | 16 `.nv`, ~26 KB | Formatting/levels, no OS sink by itself | Runtime log_emit/OutputDebugString must provide output |
| `binary-reader` / `binary-writer` / `byte-order` | pure | Byte buffer helpers | Could help later, still built on managed strings/lists |

**Models/partial OS-facing packages (not usable as runtime primitives):**

| Package | Declared behavior | What is missing for runtime |
|---|---|---|
| `environment` | Pure value type + limited interpreter builtins; native runtime only exposes `noctivue_rt_env_set` | Enumeration, `env_get` outside interpreter, args, cwd, unset; OS env block |
| `process-spawn` | Interpreter `process_run_builtin` only | Native spawn, wait, kill, pid, stdio pipes, exit code |
| `clock`, `instant`, `monotonic-clock` | Pure deterministic values; VM-only `time_mono_ms_builtin` | Real OS clocks, sleep, monotonic/wall time, timer queue |
| `atomic-operations`, `mutex`, `async-core`, `cancellation` | Semantic/data models with documented refusals; no hardware atomics/wait queues/threads | Compiler atomic/volatile intrinsics, thread/TLS support, OS wait/wake primitives |
| `tcp`, `udp` | Pure APIs that report capability unavailable / no socket builtins | Winsock/BSD socket runtime layer, handles, async/blocking behavior |
| `secure-random` | Package surface with no OS entropy | `BCryptGenRandom`/`ProcessPrng`/OS entropy import |
| `foreign-function-interface` | Declarative descriptors/bindings metadata; **never calls native code** | Actual trampoline/dynamic symbol resolution or compile-time FFI; belongs in compiler/runtime |
| `platform-info`, `system-info` | Metadata/model surfaces | Real OS query calls (version, CPU, memory, paths) |
| `backtrace`, `stack-trace`, `panic-hooks` | Formatting/type/hook models; no unwinder/symbolizer | Stack walking/unwind tables/symbolication (deferred/optional) |

Other packages (`result`, `option`, `outcome`, `either`, `maybe`, `version`,
`semver`-adjacent utilities, `date`, `locale`, `ui`, `resource-*`, etc.) are
application-level or data-model libraries. They do not provide OS primitives.

### 6.4 `stdlib` core/collections/strings/io/fs/net findings

- `stdlib/collections/list.nv` is explicitly a **runnable read-only subset**:
  monomorphic Int/String/Bool list helpers, not a generic collection API.
  Growth helpers use the interpreter/typecheck builtin `list_append_builtin`,
  which has **no native backend implementation** in this checkout, so those
  helpers are not portable native APIs.
- `stdlib/collections/map`/`set`/`queue`/`stack`, `stdlib/strings/builder.nv`,
  `unicode.nv`, and `stdlib/core/types.nv` are reserved headers with no
  implementation code.
- `stdlib/io/stdin.nv` and `io/stderr.nv` report unavailable: the runtime
  exposes `io_write`/`io_writeln` output but no stdin read or stderr stream
  builtin. `io/buffer.nv` is a value-semantics string wrapper, not a runtime
  byte buffer/stream.
- `stdlib/strings/ffi.nv` is a prototype using `calloc`/`free`/`alloc_string`
  and raw pointer indexing; those names are not a complete native runtime
  memory contract (especially `alloc_string` semantics) and should be replaced
  by explicit runtime/kernel functions.
- `stdlib/fs/directory.nv` works in the interpreter/VM but **native builds fail
  loudly**: aggregate `Result<[DirEntry], String>` values have no native
  representation yet. This is both a runtime gap (list/result lowering across
  ABI) and a compiler aggregate C ABI gap.
- `stdlib/net/http` and related modules are thin/placeholder on the native
  path; runtime `http_get`/`http_post`/`http_server_*` are stubs returning empty
  values or no-ops (`lib.rs` lines ~942-963). `stdlib/gui` is covered below.

### 6.5 `stdlib/gui` vs `libs/gui` vs runtime-native GUI

- `stdlib/gui` has **35 `.nv` files** and **105 `extern "C"` declarations**
  (101 distinct names) that bind directly to native runtime symbols. The
  Windows backend currently supplied by `runtime-native::gui_windows` is the
  only implemented native backend; Linux/macOS are experimental software
  rendering (Winit/softbuffer/fontdb/fontdue/image) with no live-display
  acceptance; Android is build-tested/unverified; web is a limited proof of
  concept. `stdlib/gui` is not platform-neutral all the way down—its
  `windows.nv`, `scroll.nv`, `accessibility.nv`, `gesture.nv`, `motion.nv`,
  `text.nv`, and `render_offset.nv` directly declare runtime externs.
- `libs/gui`'s 34 packages are **renderer-free** widget/layout/theme/state
  packages. They contain no OS handles, renderers, or platform adapters and
  therefore cannot implement `noctivue_gui_*`. They are potentially valuable
  for shared pure-model UI work once a native adapter exists, but they do not
  reduce the native GUI backend port's OS/ABI work.
- The runtime has **138 `noctivue_gui_*` exports**, more than the 101 distinct
  GUI names referenced from `stdlib/gui`; some are callbacks/internals or
  platform-specific entry points. Any port must inventory every export and
  decide port / stub / remove-with-ABI-version.

### 6.6 Reuse assessment: what can the rewritten runtime actually use?

| Runtime need | Existing usable package? | Verdict |
|---|---|---|
| Allocator, raw memory, arena | None (`allocation-profiler` is scaffold) | **Implement in runtime kernel in Noctivue** |
| C ABI/layout annotations | None (`calling-conventions`/`c-abi` are scaffolds) | **Compiler/typechecker/backend work**, not a library |
| Atomics, TLS, threads, mutex/condvar | None; `stdlib/packages` models only; `libs` scaffolds/empty | **Implement compiler intrinsics + runtime sync layer** |
| OS entry/argv/env/cwd | None (`environment`/`cli-arguments` models; runtime only `env_set`) | **Entry stub + Win32 layer in runtime**; expose later via stdlib wrappers |
| Filesystem/IO/stdio | None (`stdlib/io` stdin/stderr unavailable; `fs/directory` native-unsupported) | **Implement Win32 file/std-handle layer in runtime** |
| Clocks/timers/sleep | None; pure clock packages, VM-only mono builtin | **Implement Win32 timing/timer layer** |
| Sockets/networking | None; `tcp`/`udp` capability errors, HTTP stubs | **Implement Winsock/WinHTTP layer if required; otherwise keep HTTP stubs explicit** |
| Entropy/random | None; `secure-random` no OS entropy | **Win32 BCrypt/ProcessPrng import** |
| Node foreign runtime | `json` (pure, managed) only for JSON protocol; `foreign-function-interface` descriptors-only | **Runtime process/pipe/thread layer + minimal JSON writer/parser**; reuse `json` only after managed runtime exists |
| GUI native host | `libs/gui` pure widgets only; no renderer | **Port Win32/GDI/GDI+ adapter in Noctivue or bridge legacy component** |
| App-level formats/path/args/log | `libs/json`, `stdlib/packages/json`, `path`, `cli-arguments`, `structured-logging` (pure) | Reuse after core runtime works; not bootstrap dependencies |
| Backtrace/symbolication | Models only; no unwinder | Optional/deferred |

**Key conclusion:** none of the existing `libs/` or `stdlib/packages` packages is
a usable substitute for the missing low-level runtime capability. Most are
either pure managed code built on the same runtime primitives we need to
bootstrap, explicit models of OS behavior, or empty/identity scaffolds. They
should be reused **above** the new runtime layer, and several should gain
OS-backed adapters **after** the kernel exposes the primitives. The runtime
itself must own an internal `kernel`/`platform` layer (not depend on public
`stdlib/packages`) to avoid a circular bootstrap and to keep ABI control.

Suggested follow-on packaging:

1. Keep the runtime kernel inside `runtime-native-nv` (or whatever final name),
   not in `libs/`. Public `stdlib/packages` wrappers can depend on runtime ABI
   v2 primitives once stable.
2. For public packages that currently model OS features (`environment`,
   `process-spawn`, `clock`/`instant`/`monotonic-clock`, `atomic-operations`/
   `mutex`/`async-core`, `tcp`/`udp`, `secure-random`,
   `foreign-function-interface`), add a documented **adapter/backend layer**:
   pure model remains for interpreter/VM tests, and a native adapter calls the
   runtime's OS-backed functions when available. Report capability errors
   honestly when the host backend lacks support.
3. Fill or remove misleading identity scaffolding for runtime-critical `libs/`
   packages in a separate roadmap. In the meantime, do not cite those package
   directories as implemented dependencies. At minimum mark READMEs “not
   implemented—identity scaffold” consistently (the calling-conventions sample
   already says “Status: 0.0.1 scaffold”). Some READMEs may overstate intent;
   audit runtime-facing ones.
4. Add a dependency/status check in CI that distinguishes empty, identity
   scaffold, model-only, interpreter-only, VM-only, and native-capable packages
   so future reports/releases do not treat scaffold names as delivered
   functionality.

## 7. Proposed Noctivue runtime architecture

### 7.1 Layered module map

The rewritten runtime should be a standalone Noctivue package compiled in the
runtime-free profile, not an ordinary user package importing `stdlib`. A
possible source layout (repo path `runtime-native-nv/`; final name is
bikeshedding):

```text
runtime-native-nv/
  kernel/                 # runtime-free profile, raw pointers + intrinsics
    abi_types.nv          # pointer-sized ints, layout constants, opaque handles
    ptr.nv                # pointer/slice helpers, raw load/store, offset_of
    mem.nv                # allocator: VirtualAlloc/HeapAlloc + arenas/free lists
    atomics.nv            # atomic/fence intrinsics, spin/once helpers
    tls.nv                # thread-local slots (TlsAlloc initially, native TLS later)
    panic.nv              # abort/panic path, trap helpers
    string_raw.nv         # raw UTF-8/UTF-16 buffers, header layout builders
    list_raw.nv           # raw list header/get/append implementation
    sync.nv               # mutex/rwlock/condvar/once built on atomics + OS wait
    table.nv              # handle slab/generation tables, static table
  platform/
    windows/
      imports.nv          # extern "C" Win32/GDI+/WinSock/BCrypt declarations
      entry.nv            # noexcept entry, args/env, ExitProcess, subsystem glue
      thread.nv           # CreateThread/Wait/TlsAlloc/events/SRWLOCK wrappers
      fs.nv               # CreateFileW/ReadFile/WriteFile/FindFiles/stat/cmdline
      time.nv             # QueryPerformanceCounter/GetSystemTimePreciseAsFileTime/Sleep
      process.nv          # CreateProcessW, pipes, handles, wait/kill
      net.nv              # Winsock2/WinHTTP only if enabled
      random.nv           # BCryptGenRandom/ProcessPrng
      gui/                # Win32/GDI/GDI+ host, split by concern
        window.nv, paint.nv, input.nv, text.nv, ime.nv, hidpi.nv,
        controls.nv, scroll.nv, gesture.nv, motion.nv, render_offset.nv,
        accessibility.nv (optional), skia.nv (optional)
    linux/                # later: syscalls/libc layer, entry, TLS
    macos/                # later: libSystem/Mach-O layer
    android/              # later: NDK/JNI/native activity
    wasm/                 # later/optional
  rt/                     # managed ABI implementations, exports noctivue_rt_*
    alloc.nv
    arc.nv
    statics.nv            # compatibility map/table; new compiler uses real statics
    string.nv
    list.nv
    print.nv
    math.nv               # checked div/rem, frem, int/float formatting
    io.nv                 # io_write/io_writeln; later stdin/stderr
    fs.nv
    env.nv
    log.nv
    time.nv               # sleep_ms
    http.nv               # explicit stubs or real implementation
    dashboard.nv          # 2 demo exports
    exports.nv            # re-export manifest / compile unit roots
  gui_abi/                # noctivue_gui_* exports and handles
    registry.nv, window.nv, widgets.nv, scroll.nv, gesture.nv,
    motion.nv, text.nv, render_offset.nv, accessibility.nv, skia.nv
  foreign/
    node_bridge.nv        # JSON-lines protocol; process/pipe/thread/JSON helpers
  tests/                  # runtime-free unit tests, ABI/layout tests, smoke
  build/                  # dev packaging scripts: compile objects/archives/manifest
  runtime-abi.json        # generated ABI contract / layout manifest
  README.md
```

This is intentionally fine-grained; the kernel may start as a handful of files
and split as code grows. Keep GUI out of the mandatory core archive so console
programs and a CLI build don't pull Win32 UI code, GDI+, or optional Skia.

### 7.2 Implementing the 43 `RUNTIME_IMPORTS` rows and remaining core exports

Group behavior and migration notes:

1. **Allocation/strings/lists (`alloc`, `str_from_parts`, `str_from_int`,
   `str_from_float`, `str_from_bool`, `str_from_char`, `str_concat`,
   `string_char_at`, `string_eq`, `string_push`, `string_pop`, `list_get`,
   `list_append`):** reimplement exact header/pointer semantics from
   `trial/RUNTIME_ABI.md` on kernel raw buffers. Replace lock-heavy/leaky
   internals with a real allocator and sane growth. Keep any process-lifetime
   allocation behavior only where ABI/compiler cannot free; do not invent new
   destructor calls in v1. Must preserve UTF-8 byte-length vs character
   indexing behavior (status doc notes `.length` counts UTF-8 bytes while
   indexing steps by character), string equality, push/pop semantics, and
   list bounds behavior/traps. Verify against existing runtime tests and
   differential tests.
2. **ARC (`arc_alloc`, `arc_retain`, `arc_load`, `arc_release`):** implement
   slab/generation handles and atomic refcount; define invalid-handle behavior
   (trap/panic, not UB) and test leak/free counts. Avoid global `HashSet`
   validation and mutex on every access.
3. **Statics (`static_load`, `static_store`):** keep ABI-compatible dense table
   or delegate to compiler-emitted real statics; ensure old objects still work.
   New compiler code should bypass these calls (G4). If both coexist, document
   ID assignment ownership and range validation.
4. **Math/traps (`checked_sdiv`, `checked_udiv`, `checked_srem`,
   `checked_urem`, `frem`, `panic`, `div_by_zero` if exported):** implement
   exact signed/unsigned edge cases (MIN/-1 overflow, divide by zero, remainder
   sign, float remainder semantics) and panic behavior/exit code. No Rust
   formatting; integer/float to string must be implemented in Noctivue with
   tests for boundaries, NaN/inf, negative zero.
5. **I/O/OS basics (`print`, `io_write`, `io_writeln`, `fs_exists`, `env_set`,
   `log_emit`, `sleep_ms`):** print/output goes to stdout handle with UTF-8
   bytes; add stderr/stdin/args/env enumeration in a future ABI. `env_set` uses
   Win32 `SetEnvironmentVariableW` after UTF-16 conversion. `log_emit` writes
   structured line to stderr/log or `OutputDebugStringW` per current contract
   (read current `lib.rs` behavior and preserve). `fs_exists` uses
   `GetFileAttributesW`; path handling must support Unicode. `sleep_ms` uses
   `Sleep`; negative values defined.
6. **HTTP (`http_get`, `http_post`, `http_server_register`,
   `http_server_shutdown`, `http_server_start`, `http_server_serve`):**
   current runtime is stubs/no-ops. For 1.0 core, keep identical stub behavior
   explicitly unless networking is in scope; if implementing, use WinHTTP or
   Winsock + a real server loop, with clear capability/status documentation.
   Do not silently change return conventions.
7. **Character comparisons (`char_gt`, `char_le`, `char_eq`, plus
   `string_eq`):** scalar comparisons matching existing semantics (Unicode
   scalar `Char`/UTF-8 behavior). Easy but ABI-tested.
8. **Five runtime exports beyond `RUNTIME_IMPORTS`:** `noctivue_rt_string_to_cstr`,
   `noctivue_rt_cstr_free`, `noctivue_rt_str_from_str`,
   `noctivue_rt_div_by_zero`, and `noctivue_rt_strlen` must remain defined for
   compatibility. Inventory all 46 from source and manifest; do not rely only
   on the 43-row import table.
9. **Dashboard (`noctivue_dashboard_echo`, `noctivue_dashboard_arith`):**
   trivial string/arithmetic exports; preserve exact semantics and linkage so
   dashboard examples keep working.

### 7.3 Windows x64 platform layer

For 1.0.0, call Win32 APIs directly from Noctivue `extern "C"` declarations.
No C/CRT shim required. The minimal import set should be inventoried by
feature and generated into the import manifest; initial shapes:

- **kernel32:** `GetStdHandle`, `WriteFile`, `ReadFile`, `GetLastError`,
  `ExitProcess`, `HeapAlloc`/`HeapFree`/`GetProcessHeap` or
  `VirtualAlloc`/`VirtualFree`, `GetCommandLineW`, `GetEnvironmentStringsW`,
  `FreeEnvironmentStringsW`, `GetModuleFileNameW`, `GetCurrentDirectoryW`,
  `SetEnvironmentVariableW`, `GetFileAttributesW`, `CreateFileW`, `CloseHandle`,
  `ReadFile`, `WriteFile`, `GetFileSizeEx`, `SetFilePointerEx`, `FindFirstFileW`/
  `FindNextFileW`/`FindClose`, `Sleep`, `QueryPerformanceCounter`,
  `QueryPerformanceFrequency`, `GetSystemTimePreciseAsFileTime`,
  `CreateThread`, `WaitForSingleObject`, `WaitForMultipleObjects`,
  `TlsAlloc`/`TlsGetValue`/`TlsSetValue`/`TlsFree`, `InitializeSRWLock`,
  `AcquireSRWLockExclusive`/`ReleaseSRWLockExclusive`, `InitializeConditionVariable`,
  `SleepConditionVariableSRW`, `WakeConditionVariable`, `WakeAllConditionVariable`,
  `WaitOnAddress`/`WakeByAddressSingle`, `CreateEventW`/`SetEvent`/`ResetEvent`,
  `GetProcessHeap`, `OutputDebugStringW`, `GetCurrentProcessId`/`GetCurrentThreadId`,
  `GetModuleHandleW`/`LoadLibraryW`/`GetProcAddress` (optional dynamic), etc.
- **user32/gdi32/gdiplus** for GUI (window class/creation/messages, painting,
  text, GDI objects, GDI+ startup/shutdown and drawing) matching `gui_windows.rs`
  imports.
- **shell32** (`CommandLineToArgvW`, maybe `SHGetFolderPathW` if needed),
  **ole32** (`CoInitializeEx` if clipboard/dialogs require), **comdlg32**
  (file dialogs), **imm32** (IME), **advapi32** (optional registry/security),
  **ws2_32/winhttp** only if networking is enabled, **bcrypt**/`ProcessPrng`
  for secure random, **winmm** if timers/media needed.
- **Process/Node bridge:** `CreatePipe`, `SetHandleInformation`, `CreateProcessW`,
  duplicate/inherit handles, `TerminateProcess`, `GetExitCodeProcess`,
  thread-safe job object/process tree kill, plus stdin/stdout/stderr pipe I/O.
  Node worker is launched by path configured by the CLI/runtime; do not hardcode
  an installed Node version unless current behavior requires it.

Do not bundle a full Windows SDK import library set. Declare only needed APIs
and generate the matching minimal imports.

### 7.4 GUI strategy and staging

The 138 GUI exports fall into two classes:

1. **Platform-neutral behavior currently implemented in Rust** (scroll physics,
   gesture recognition, animation state, text measurement helpers, render
   offsets, accessibility model, GUI registry/utilities). These can be ported
   to Noctivue mostly mechanically once core primitives exist; they are good
   early candidates for translation/equivalence tests against the Rust runtime.
2. **OS/renderer adapters** (Win32 window/message loop, GDI/GDI+ drawing,
   controls, IME, HiDPI, fonts/images, Skia, Winit/softbuffer for Linux/macOS/
   Android, accessibility/accesskit, web). These are the large, platform-
   verified part.

Recommended staging:

- **Core 1.0.0 scope:** port the Windows adapter required by the shipped
  `stdlib/gui` path, or explicitly keep GUI out of the “Noctivue-native runtime
  complete” claim. Prioritize: window lifecycle/message loop, event decoding,
  basic widget painting/layout, text/fonts, images, clipping/scrolling,
  HiDPI, IME/input, teardown/error handling. Implement optional features
  (accessibility, Skia/Skia GL, gesture/motion extras) in priority order; for
  any symbol not yet ported, either return the documented error code (for
  optional entry points) or do not ship that feature; never silently no-op.
- **Bridge if 1.0.0 must ship full GUI immediately:** package the existing
  Rust GUI adapter as an **optional compatibility component** (ideally a
  separately distributed DLL/object or optional runtime flavor) rather than
  dragging Cargo/rustc/MSVC into the base SDK. This preserves existing GUI
  apps while the core toolchain stays Rust-free. Be explicit about the tradeoff
  and its separate footprint; do not hide the compatibility component inside
  the core runtime archive. Over time replace it with the Noctivue adapter and
  remove it in a later release. A DLL boundary can isolate CRT/allocator
  concerns, but calls across the ABI must not pass Rust-allocated objects owned
  by the other side; handle ownership rules carefully.
- **Later platforms:** Linux/macOS/Android/WASM port only after Windows core
  and Windows GUI are stable and the platform intrinsics/syscall layer exists
  (G12). Existing code states Linux/macOS GUI is experimental and unverified;
  do not claim parity.

### 7.5 Foreign runtime and other optional components

`foreign_runtime.rs` (~24 KB) spawns a Node worker over stdio with line-delimited
JSON, using `serde_json` for serialization and thread-local last-result state.
The rewrite can:

- keep `foreign_runtime` out of the mandatory core archive (optional feature /
  archive member) so console programs don't carry it;
- implement its protocol with a small hand-written JSON reader/writer in the
  kernel/foreign module (only the fixed message shapes needed) or reuse
  `stdlib/packages/json` once the managed runtime layer exists;
- use the Win32 process/pipe/thread primitives from §7.3, including robust
  cleanup/timeouts and UTF-8/UTF-16 conversion;
- preserve thread-local last-error/last-result semantics and test against the
  existing `examples/m7-interop` tests.

WASM (`wasmtime`), Skia, accessibility, and platform GUI backends stay optional
components with separate object archives and feature flags; none belongs in the
mandatory `RUNTIME_IMPORTS` core.

---

## 8. New build, link, and SDK packaging design

### 8.1 `noct build` pipeline after the rewrite

Target pipeline for Windows x64:

```text
noct build app.nv --target x86_64-pc-windows-msvc [--subsystem ...]
  1. Load package graph, evaluate cfg/features, resolve SDK stdlib/runtime.
  2. Typecheck/lower to NIR; compile app modules to COFF object(s) via Cranelift.
     - hosted profile emits calls to the 43 `RUNTIME_IMPORTS` rows only as used,
       or via the mandatory ABI shim;
     - collect extern imports (DLL + symbol), exports, entry/subsystem flags.
  3. Load prebuilt runtime manifest + core archive from SDK:
       lib/noctivue/runtime/windows-x64/noctivue_rt_core.lib
       lib/noctivue/runtime/windows-x64/imports/*.lib (or generate import libs)
     Select optional archives from used features/symbols (gui/net/foreign/a11y).
  4. Invoke bundled linker driver:
       lld-link /NODEFAULTLIB /ENTRY:noctivue_entry /SUBSYSTEM:... /OPT:REF
                /DYNAMICBASE /NXCOMPAT /HIGHENTROPYVA /DEBUG (optional)
                app.obj noctivue_rt_core.lib [optional.lib] imports\*.lib
                /OUT:app.exe /MAP:app.map (optional)
     (or internal PE linker: same inputs/metadata, directly emit PE import table)
  5. Validate output: no CRT/default libs, no unexpected imports, entry/subsystem
     match manifest, write output atomically, optional PDB/map.
```

No temporary Cargo workspace, `Cargo.toml`, `Cargo.lock`, `build.rs`,
`ROOT_RUNTIME` rooting hack, or `cargo build` invocation. `cargo`/`rustc`/MSVC
are only needed by Noctivue compiler contributors building `noct.exe` from
source, not by SDK users building Noctivue programs.

Caching:

- Ship runtime objects/archive prebuilt in SDK; cache nothing per-user for
  them.
- Compile user objects into the package/output build dir; optionally cache
  per-file object hashes keyed by compiler version + flags + source hash.
- Do not create a `%TEMP%/noctivue-target-cache` tree. If a temp dir is needed,
  use a small per-invocation temp dir cleaned after link, and honor
  `NOCT_BUILD_CACHE` only for explicit opt-in artifacts.
- `--emit obj`/`--emit asm`/`--emit map` developer options are useful for ABI
  tests and debugging; `--debug` maps to debug object info/linker PDB.

### 8.2 Linker choice for 1.0.0

Recommendation: **ship `lld-link` (and the minimal license/notice) plus a
generated minimal Win32 import-library set for 1.0.0; build a pure-Noctivue PE
linker as the post-1.0 replacement.** Rationale:

- `lld-link` handles COFF relocations, COMDAT GC, imports/thunks, PE headers,
  subsystem, entry, map/PDB, deterministic flags, and Windows x64 edge cases
  far faster than writing a linker concurrently with compiler/runtime changes.
- It is a few megabytes, not a >1 GB toolchain; the SDK stays in the tens of
  megabytes (dominated by `noct.exe`/LSP), and users need no Cargo/rustc/MSVC.
- It still requires dynamic libraries/import libs; generate only the fixed
  Win32 import set from a checked-in symbol→DLL manifest (or implement a small
  COFF import-library writer in repo tooling). Tests must run in a clean VM
  with no Windows SDK installed to catch accidental reliance on system `.lib`
  files.
- Eliminate C runtime startup with `/NODEFAULTLIB` + explicit `/ENTRY`; verify
  generated code does not reference compiler-rt/CRT helpers. If `lld-link`
  wants a subsystem-specific entry (`mainCRTStartup` default), specify the
  custom entry `noctivue_entry` (or `noctivue_wWinMainCRTStartup` equivalent)
  and test both console and GUI subsystem binaries.

End state (post-1.0 or parallel spike): a pure-Noctivue (or Rust helper inside
`noct`, not shipped as external tool) PE/COFF linker that:

- parses COFF objects/archives produced by Cranelift/LLVM;
- performs symbol resolution, COMDAT/section GC, relocations (AMD64 + base
  relocs), PE layout, import directory/IAT synthesis directly from
  `#[link]` metadata, entry/subsystem, optional map/PDB, TLS/`.pdata` handling;
- eliminates even `lld-link` and import-library files from the SDK.

Until that exists, document `lld-link` as the bundled linker D7 permits. Do not
claim “no external binary at all” prematurely.

### 8.3 SDK layout and packager changes

Proposed staged SDK layout:

```text
noctivue-<version>-x86_64-pc-windows-msvc/
  bin/
    noct.exe
    noctivue-lsp.exe
    lld-link.exe                 # 1.0.0 bundled linker (or internal in noct)
  lib/noctivue/
    stdlib/                      # Noctivue stdlib .nv sources (as today)
    runtime/
      windows-x64/
        noctivue_rt_core.lib     # mandatory 43-row ABI shim + core runtime
        noctivue_rt_gui.lib      # only if GUI shipped
        noctivue_rt_net.lib      # optional
        noctivue_rt_foreign.lib  # optional
        imports/                 # minimal generated Win32 import libs if needed
        runtime-abi.json         # symbol/signature/layout/target manifest
    runtime-native-src/          # optional Noctivue source for audit/rebuild
  share/noctivue/docs/
  share/noctivue/templates/
  LICENSE, THIRD_PARTY_NOTICES, README.md, SHA256SUMS, sdk.json
```

Changes to `tools/package-sdk/package-sdk.ps1`:

- Replace copying `runtime-native` Rust crate with building/staging the
  Noctivue runtime objects using the built `noct.exe` (or consuming CI-built
  artifacts) and verifying their manifest/export table.
- Stage the bundled linker and generate minimal import libs; record versions
  and notices in `sdk.json`/notices. If pure-Noctivue linker lands, omit
  `lld-link.exe`.
- Update `tools/package-sdk/README.md` requirement text from “requires `cargo`
  and a C linker” to “native builds require only the SDK; bundled linker”
  once implemented.
- Add a clean-room SDK acceptance step: unpack zip on a Windows x64 machine/VM
  without Rust, Cargo, MSVC, Windows SDK, or network; run
  `noct build examples/hello.nv`; run the produced exe; inspect imports; build
  a GUI/optional sample if shipped; verify MSI/zip size and no bundled large
  toolchain.
- Reproducible archives: deterministic runtime objects/manifest, normalized
  timestamps, stable linker timestamps/checksum policy, no absolute build paths
  in objects/PDB unless `--debug`; verify two runs hash-equal.

### 8.4 Toolchain self-hosting boundary

The compiler itself (`noct.exe`, LSP) remains Rust for the foreseeable 1.0.0
cycle; D7 is about the native runtime/toolchain needed to **build Noctivue
programs**, not necessarily about rewriting the compiler in Noctivue. Building
`noct.exe` from source still uses Cargo/Rust. That is acceptable for
contributors; SDK end users should not need it. Packaging must clarify this
boundary in docs. If the compiler is later self-hosted, the runtime-free
profile and direct linker are prerequisites anyway.

## 9. Efficiency: matching Rust and targeting C++-class performance

### 9.1 What the current runtime costs

The existing Rust runtime is not a high bar in its hot paths:

- `noctivue_rt_static_load`/`store` take a global `Mutex<HashMap<u64, u64>>`
  on every access.
- `noctivue_rt_arc_retain`/`load`/`release` take a global
  `Mutex<HashSet<usize>>` on every operation, plus the ARC object's own atomic
  refcount. Every access allocates/locks in effect.
- `noctivue_rt_list_append` allocates a fresh `[len, e...]` record and copies
  the entire old list for every append (ABI value semantics); the old buffer is
  not freed.
- String concatenation builds a Rust `Vec`, copies into a fresh leaked header/
  buffer; every string literal calls `str_from_parts` and allocates a new
  16-byte header + bytes.
- `print` locks stdout and flushes after every call; integer/float formatting
  goes through Rust's formatter.
- Rust `Box`/`Vec`/`HashMap`/`std::sync` bring allocator calls, generic
  machinery, panic/unwind paths, and hidden initialization into a C ABI
  intended to be minimal.

A Noctivue runtime that replaces statics with direct symbols, ARC handles with
slab/generation entries, allocations with an arena/size-class allocator, and
I/O with buffered Win32 handles should beat the current runtime on typical
workloads while shrinking runtime object size and startup cost. Even a
straightforward correct rewrite should aim for no regression; the design below
is how to go beyond.

### 9.2 Runtime fast paths

1. **Real statics and TLS (G4):** direct loads/stores with constant addresses;
   no lock/hash lookup. This alone removes a mutex from every static access in
   compiled programs.
2. **Handle tables instead of pointer-validation hash sets:** slab of entries
   `{generation, refcount/atomic, value, flags}`; handle = index + generation.
   Load/retain/release are array indexing + atomic ops. Check validity in O(1)
   without hashing. Free-list reuse avoids unbounded growth; generation catches
   stale handles in debug/checked builds. Decide whether release frees; preserve
   ABI semantics and tests.
3. **Allocator tailored to runtime objects:**
   - Windows virtual-memory reservation + size-class free lists
     (8/16/32/64/128/256...), per-thread caches with atomic/owned refill,
     large allocations via `VirtualAlloc`/`HeapAlloc`.
   - alignment support; no zeroing unless required (avoid `alloc_zeroed` for
     every string header if caller writes immediately); `realloc`/in-place
     growth where representation permits.
   - optional debug mode with guard bytes, freed-fill, leak counters, and
     allocation sampling; keep checks compiled out in release via cfg/feature.
   - process-lifetime arenas for immutable literals/tables if ABI has no free;
     avoid leaking through OS heap calls per object.
4. **Strings:**
   - keep exact UTF-8 header layout; use arena/static headers for literals
     where possible (compiler-emitted static `.rdata` header containing
     pointer+len would avoid `str_from_parts` allocation; add as optimization
     once static data/relocations exist, with ABI fallback).
   - ASCII fast path for `string_char_at`/length/equality; still handle
     multi-byte UTF-8 and invalid-input traps per contract.
   - `string_eq` length check + `memcmp` inline; `str_concat` single allocation
     with `memcpy`, no intermediate `Vec`; `push`/`pop` reallocate/grow as
     semantics require but keep capacity in side table or new header version
     if ABI v2 allows.
   - buffered `io_write`/`print` to a small thread-safe output buffer, flushing
     on newline/large write/exit; preserve observable ordering and trap
     messages. Do not flush every byte/call.
   - implement integer formatting with a simple backwards digit loop; float
     formatting is the hard part: match the VM/interpreter/Rust `{}` output
     contract (shortest round-trip, NaN/inf, negative zero, exponent rules)
     with a dedicated Ryu/Grisu/Dragonbox-style algorithm in Noctivue and a
     differential test corpus. This is a non-trivial subproject; do not assume
     naive `%g` formatting passes parity tests.
5. **Lists:** ABI v1 `[len, elements...]` value semantics implies fresh-list
   copies on append; optimize allocation/copy (single allocation, `memcpy`, no
   redundant zeroing/checking) and let the compiler eliminate copies when it
   can prove uniqueness/non-escape or add an in-place fast path for `var` lists
   whose old value is dead. ABI v2 should consider a capacity/refcount header
   to make repeated append O(1) amortized and allow safe free/reuse; document
   value semantics carefully for aliasing/observable behavior. Do not silently
   change v1 behavior.
6. **Panic/traps:** cold, out-of-line abort path, no Rust formatting/unwind.
   Keep the trap exit code (`NOCTIVUE_TRAP_EXIT_CODE = 1`) and exact messages
   where tests depend on them. Move error formatting to a small raw buffer
   writer; avoid allocating on the panic path.
7. **Threading/synchronization:** uncontended mutex fast path with one atomic
   CAS; `Once` fast path one relaxed/acquire load; no global locks around
   independent subsystems. Event loop/window registry per-thread where
   possible, with documented cross-thread ownership.

### 9.3 Compiler/backend improvements that multiply runtime wins

Runtime micro-optimizations cannot compensate for poor codegen. Pair the
rewrite with:

- **Compiler intrinsics for hot ABI operations:** let lowering inline common
  cases instead of calling C ABI on every element:
  - string/list length/header field loads, index loads after explicit bounds
    check, element stores; keep traps out-of-line;
  - pointer offset/load/store, `memcpy`/`memset` for small constant sizes;
  - `sizeof`/`alignof`/`offset_of` folded to constants;
  - direct static/TLS address lowering;
  - simple integer formatting maybe runtime call, not inlined.
  This preserves ABI exports for external/old objects while new code avoids
  call overhead and unlocks alias analysis/vectorization.
- **Bounds-check and trap elimination:** prove index checks redundant in
  loops; keep explicit checks where safe; ensure trap path cold.
- **Inlining and interprocedural optimization:** Cranelift optimization level
  for speed, inlining of small helpers across Noctivue modules; consider
  compiling runtime kernel `.nv` together with the program or embedding
  NIR/bitcode for inlining of tiny helpers, while prebuilt archives keep the
  SDK small. If a custom LLVM pipeline is used later, LTO/ThinLTO could inline
  runtime hot paths; for 1.0.0, compiler-recognized intrinsics are more
  tractable. Do not let cross-language ABI boundaries block optimization of
  Northstar loops.
- **Fast calling convention at internal boundaries:** public ABI stays C for
  compatibility; internal kernel/runtime helpers can use a compiler-known
  internal calling convention with less spilling once supported. Kernel
  functions returning raw values should inline.
- **Struct layout/copy lowering:** avoid emitting helper calls for aggregate
  copies; use `memcpy` intrinsic with known size; optimize small fixed copies
  into moves; avoid stack zeroing unless required.
- **Target tuning:** x86-64-v2/v3 feature selection behind an explicit target
  CPU/feature option (baseline x86-64 remains default for compatibility);
  release builds enable size/speed options deliberately; compare Cranelift
  optimization settings. There is also an in-progress LLVM backend
  (`compiler/src/backends/llvm.rs`, modified in this tree); evaluate its
  maturity before relying on LLVM for 1.0.0. Both backends must share ABI and
  intrinsic lowering so switching backends doesn't break the runtime.
- **Startup/size:** no CRT, no Cargo shim, no global C++/Rust constructors;
  minimal initialization; section GC removes unused runtime/GUI code; dead
  import elimination reduces executable imports and load time. Measure both
  executable size and startup latency.

### 9.4 GUI/rendering efficiency

The current Windows GUI host has to be carefully ported rather than merely
translated:

- Keep the message loop event-driven and blocking (`MsgWaitForMultipleObjectsEx`
  / `GetMessageW`) with no busy polling; batch invalidation with damage
  rectangles (the managed `retained.nv` already tracks partial frames; preserve
  that advantage).
- Cache GDI objects (fonts, pens, brushes, bitmaps), DC/back-buffer surfaces,
  font metrics and text-run measurements; avoid creating/destroying GDI
  objects per paint/widget; release resources deterministically on teardown
  and failure paths.
- Double-buffer painting into a reusable DIB/offscreen surface; blit once per
  frame; use clipped regions for partial repaints.
- Avoid allocations and locks in the per-frame path: persistent widget/node
  storage, preallocated command buffers, per-widget state, inline small
  strings/colors/rects; use the arena/kernel data structures.
- Handle Win32 DPI changes, IME composition, key repeat, pointer capture, and
  focus correctly; correctness precedes frame-time micro-optimization.
- Keep optional Skia/GL/accessibility out of the default binary; if enabled,
  isolate initialization/teardown and GPU resource lifetime. Current optional
  Rust features show the boundary; port only when required.
- Benchmark with both real window paint and headless draw-command/layout
  generation; compare current Rust runtime vs Noctivue runtime on identical
  workloads before claiming improvement.

### 9.5 How to beat C++ honestly

“Beat C++” should be stated as a measurable engineering goal, not a universal
property. Modern C++ compilers are excellent at scalar optimization, while
C++ GUI toolkits have decades of tuning. Realistic advantages for a Noctivue
runtime:

- **Startup and footprint:** no CRT, no Cargo/MSVC artifacts, small direct-linked
  executable, fewer imports/DLLs, minimal runtime init. C++ binaries often carry
  a runtime/DLL or larger init; measure on clean VMs.
- **ABI boundary overhead:** pure-Noctivue UI/layout/state code can run without
  the current Rust/stdlib abstraction overhead; runtime operations use direct
  statics, slab handles, arenas, and inline fast paths rather than generic
  containers/locks. This should beat the *current Rust runtime* and naive C++
  wrapper designs.
- **Memory/control over layout:** explicit headers, arenas, no hidden RTTI/
  exceptions/unwinding, predictable allocation. Aim for lower allocations per
  operation and lower peak memory.
- **Whole-program visibility:** compiler intrinsics/GC and known runtime layout
  can eliminate calls/checks that a generic C++ library boundary cannot if the
  runtime is prebuilt.

Where beating tuned C++ is hard: tight numeric loops (backend optimizer
maturity), native GDI+ rendering itself (both call the same OS APIs), and
mature widget stacks. Set gates by workload:

| Workload | Baseline | 1.0 target |
|---|---|---|
| Hello-world startup / binary size | Current Rust/Cargo-built exe | Smallest; no CRT imports; startup <= baseline |
| Static/global access, ARC retain/load/release | Current Rust runtime | O(1), no global mutex/hash; measurable speedup |
| String concat/compare/char indexing | Current Rust runtime | Faster or within small no-regression margin; ASCII fast path |
| List build/append, JSON parse | Current Rust runtime / `stdlib/packages/json` | No >5% regression; improve allocation-heavy cases |
| File/IO/log writes | Current runtime | Buffered fast path; correct ordering/flush |
| GUI paint/input/scroll frame time | Current Rust Win32 GUI | No regression; target measurable reduction in allocations/GC pauses |
| Build time / SDK footprint | SDK with Cargo shim + temp cache | No Cargo/MSVC; SDK tens of MB; clean-machine build |

Use C++ reference implementations for a small set of equivalent runtime
microbenchmarks (allocation/string/list/GUI command generation) if a
C++ comparison is required, with identical algorithms, compiler optimization
levels, and hardware. Publish methodology and raw results; do not pick a
single microbenchmark and claim universal superiority. Track regressions in CI
with stable benchmark conditions and avoid promising impossible parity before
the backend optimization work is done.

## 10. Draft repository scaffold

The scaffold below is a proposal only; no directory has been created in the
current tree. It keeps the future Noctivue runtime separate from the existing
Rust `runtime-native/` during migration so the Rust runtime remains the
differential oracle until cutover.

```text
runtime-native-nv/
  nestpkg.nvpm                  # package identity + runtime profile/feature metadata
  README.md                     # status, build, ABI, target support
  runtime-abi.json              # generated symbol/signature/layout manifest (or generated at build)
  kernel/
    abi.nv                      # primitive aliases, pointer-sized helpers, layout asserts
    ptr.nv                      # add/sub/diff/cast, load/store unaligned, offset_of helpers
    mem.nv                      # allocator interface + Win32 virtual/heap backend hooks
    slice.nv                    # raw slice/span helpers (ptr + len)
    atomics.nv                  # atomic load/store/rmw/cas/fence wrappers
    tls.nv                      # TLS slots/access (Win32 TlsAlloc first; native TLS later)
    sync.nv                     # once, mutex, rwlock, condvar, semaphore, event
    panic.nv                    # abort/panic, trap exit code, raw error formatting
    string_raw.nv               # UTF-8/UTF-16 raw buffers and conversion
    list_raw.nv                 # raw list header/get/append implementation
    handle_table.nv             # ARC handle slab / generation table
  platform/
    windows/
      abi.nv                    # Win32 typedefs, constants, extern declarations
      entry.nv                  # noctivue_entry, args/env/cwd, ExitProcess
      io.nv                     # std handles, buffered write, stdin/stderr later
      fs.nv                     # CreateFile/ReadFile/WriteFile/Find*/stat
      time.nv                   # QPC, system time, Sleep
      thread.nv                 # CreateThread, wait, TLS, SRW/condvar/event
      process.nv                # CreateProcess/pipe/wait/kill
      random.nv                 # BCryptGenRandom/ProcessPrng
      memory.nv                 # VirtualAlloc/HeapAlloc wrappers
      network.nv                # Winsock/WinHTTP (optional archive member)
      gui/                      # see §7.4; optional archive
        window.nv
        paint.nv
        input.nv
        text.nv
        ime.nv
        hidpi.nv
        scroll.nv
        gesture.nv
        motion.nv
        render_offset.nv
        accessibility.nv        # optional
        skia.nv                 # optional
    linux/                      # post-1.0: syscall/libc adapter
    macos/                      # post-1.0: libSystem/Mach-O adapter
    android/                    # post-1.0: NDK/JNI/native activity adapter
    wasm/                       # optional/later
  rt/
    alloc.nv
    arc.nv
    statics.nv
    strings.nv
    lists.nv
    print_io.nv
    math.nv
    env.nv
    fs.nv
    time.nv
    log.nv
    http.nv                     # explicit stubs first
    dashboard.nv
    exports.nv                  # roots/export list
  gui_abi/
    registry.nv
    window.nv
    widgets.nv
    scroll.nv
    gesture.nv
    motion.nv
    text.nv
    render_offset.nv
    accessibility.nv
    skia.nv
  foreign/
    node_bridge.nv
  tests/
    abi_exports_test.nv
    layout_test.nv
    allocator_test.nv
    arc_test.nv
    string_list_test.nv
    math_format_test.nv
    sync_test.nv
    pointer_roundtrip_test.nv
    win32_smoke_test.nv
    gui_smoke_test.nv
  build/
    build-runtime.ps1           # dev: compile runtime sources with noct, emit objects/archive/manifest
    runtime_abi_schema.json
    import_allowlist.txt        # fixed Win32 DLLs/symbols for minimal import libs
```

Illustrative `nestpkg.nvpm`:

```yaml
package:
    name: runtime-native-nv
    version: 0.1.0
    description: Noctivue-native runtime for the Noctivue compiler and SDK.
    license: MIT
    x-repository: https://github.com/visionarysoftworks-sys/noctivue
# Proposed manifest sections (syntax to be finalized with the package/compiler work):
# runtime:
#     profile: runtime-free
#     targets: [x86_64-pc-windows-msvc]
#     features: [core, gui-windows, net, foreign-node, a11y, skia]
```

Scaffold rules:

- `kernel/` and `platform/` compile in the runtime-free profile. They may use
  explicit `extern "C"` declarations and compiler intrinsics; they may not use
  managed `String`/list/`print`/`static` lowering unless the feature has been
  explicitly lowered to an intrinsic/real static.
- `rt/` and `gui_abi/` export the C ABI symbols and may use explicit runtime
  calls only to kernel/rt symbols they own, never to the old Rust runtime.
- `gui/`, `network.nv`, `foreign/`, `accessibility.nv`, `skia.nv` compile into
  optional objects/archives; core archives do not reference them.
- Tests avoid `stdlib` managed libraries until the managed layer is available;
  kernel tests use raw pointers/assertions compiled in runtime-free test mode.
- The Rust baseline remains in `runtime-native/` for differential testing until
  the Noctivue runtime passes the ABI/behavior gates; don't delete or modify it
  in the scaffold phase.

---

## 11. Phased migration plan

Sizes are relative engineering effort, not calendar commitments; parallel work
is possible after Phase 0 confirms the compiler/linker path. The critical path
is compiler primitives + core runtime + direct linker; GUI is the largest scope
risk.

### Phase 0 — Bootstrap spike (prove the end-to-end path)

**Goal:** A Noctivue program with a tiny Noctivue-authored runtime runs as a
Windows x64 executable built without Cargo, rustc, MSVC, CRT, or a Windows
SDK installation.

Scope:

1. Compiler:
   - add minimal runtime-free profile (G1) that rejects implicit runtime calls
     and allows raw extern calls + pointer operations;
   - implement pointer arithmetic/round-trip (G2), basic `extern "C"` scalar
     calls, and a compiler-emitted entry stub;
   - emit per-function COMDAT sections or split-object groups; add object
     metadata for imports/subsystem.
2. Runtime sketch: `noctivue_entry` calls `noctivue_main`; implement one tiny
   `WriteFile` stdout helper (or a single runtime import used by a probe);
   no allocator/string/list yet.
3. Toolchain: write a tiny direct link driver using bundled `lld-link` with
   `/NODEFAULTLIB` + custom entry + kernel32 only; generate the minimal import
   library for the probe. Verify no CRT imports and run on a clean Windows VM
   (no Rust/MSVC/Cargo installed).
4. Freeze decisions: entry/subsystem behavior, ABI manifest schema, runtime
   profile syntax, linker packaging approach.

**Exit criteria:**

- `noct build hello.nv` produces a PE exe with no Cargo workspace/cache and no
  CRT/default-library dependency.
- `objdump`/PE import dump shows only intended Win32 imports.
- Program prints and exits with the expected status; clean-VM test passes.
- Document any compiler workaround discovered (e.g., hidden libcalls).

**Effort/risk:** medium compiler + small linker/runtime spike; highest
architectural risk retired early. If this cannot be made to work with
`lld-link` + no CRT, revisit loader/CRT strategy before porting more code.

### Phase 1 — Systems language foundation

**Goal:** The language/compiler can express the kernel and Windows OS layer
cleanly, with both backends (or the shipping backend plus a test backend)
passing ABI tests.

Implement in dependency order:

1. **G2 pointer/memory model** (pointer arithmetic, round-trip, raw load/store,
   `offset_of`, unaligned access) + tests.
2. **G3/G9 C ABI and layout** (shared layout/ABI classifier, unions,
   packed/aligned, `repr(C)` enums as needed, aggregate by-value args/returns,
   function pointers/callbacks, extern globals/statics, `link_name`, calling
   conventions, `Bool`/wchar rules) + ABI torture fixtures.
3. **G4 real statics/const data/TLS** (data emission, BSS, relocations,
   optional `#[thread_local]`/fallback TLS slots) + tests.
4. **G5 atomics/volatile/fences** + minimal OS thread/wait wrappers + stress
   tests.
5. **G6 entry/exit/argv/env/subsystem** + **G10 cfg/features** + target
   metadata.
6. **G7 object/link compilation features** (per-function sections/COMDAT,
   archives, import metadata, no-libc-builtin audit) + `--emit obj/map` debug
   options; finish linker driver robustness.
7. **G8 raw slices/bulk intrinsics** and **G13 ABI manifest/layout assertions**
   (can begin earlier and continue).

**Exit criteria:**

- A Noctivue test program uses Win32 APIs with structs/by-value returns/
  callbacks, real statics/TLS, atomics, raw buffers, and subsystems; all pass
  on Windows x64 without CRT/Cargo.
- Compiler/backend checks: layout values match Windows x64 C ABI for a fixture
  corpus; pointer round-trip/optimization tests pass; hidden helper symbols
  are absent from emitted objects.
- Manifest/export drift test runs in CI.

**Effort/risk:** large compiler work (G3/G7 especially); avoid starting full
GUI port until C ABI/layout and statics/atomics are solid.

### Phase 2 — Core Noctivue runtime (`noctivue_rt_*`)

**Goal:** Replace the Rust core runtime for the 43 imports + 3 extra runtime
exports + 2 dashboard exports, preserving behavior.

Order of implementation:

1. Kernel allocator/memory + panic/exit + raw string/list builders; unit tests
   in runtime-free mode.
2. `alloc`, `str_from_parts`, `str_from_*`, `str_concat`, `string_char_at`,
   `string_eq`, `string_push/pop`, `list_get`, `list_append` with exact ABI/
   layout/trap parity; differential tests against Rust runtime.
3. `static_load/store` table compatibility and/or compiler direct-static
   bypass; ARC slab/handle implementation; checked math + `frem`; integer/float
   formatting parity (float formatting is a dedicated task with a corpus).
4. `print`, `io_write/writeln`, `fs_exists`, `env_set`, `log_emit`,
   `sleep_ms`, `char_*`, HTTP stubs; `dashboard_*`.
5. Build runtime manifest, export archive with COMDAT/selective members,
   layout tests, allocator/ARC leak/stress tests; differential suite across
   interpreter/VM/native/Rust runtime/Noctivue runtime.
6. Optional early wins: static string-header literals, buffered stdout,
   inline fast paths for length/equality/char scanning (only after parity).

**Exit criteria:**

- All native runtime tests and core/stdlib non-GUI tests pass with the
  Noctivue runtime; symbol/signature/layout manifest matches; no undefined
  symbols/unexpected CRT references in core runtime objects.
- Runtime object/archive size and startup are at or below Rust baseline; no
  global mutex/HashMap in static/ARC hot paths.
- Runtime builds using the built `noct.exe`; no Rust runtime linked for
  core-only programs.

### Phase 3 — Replace the native build/link pipeline

**Goal:** `noct build` no longer generates Cargo shims or invokes Cargo/Rust/
MSVC for core programs; SDK ships runtime objects + bundled linker.

Scope:

1. Rewrite `cmd_build.rs` native path:
   - compile program objects, resolve runtime archive/manifest from SDK or dev
     override, invoke bundled linker driver;
   - remove Cargo staging/`build.rs`/`ROOT_RUNTIME`/shared temp target cache
     from the default path (provide an internal diagnostic fallback flag during
     migration only if needed, removed before release);
   - implement entry/subsystem/debug/map/reproducible options and clear linker
     error reporting.
2. Minimal import library generation/allowed-import manifest; no Windows SDK
   requirement.
3. Update `package-sdk` to build/stage runtime objects, bundled linker, manifest,
   notices; remove Rust runtime source requirement; update SDK README and
   `sdk.json`; clean-VM acceptance test; measure SDK/zip size.
4. Update docs/CLI help: native build requirements, target support, debug
   artifacts, no Cargo.

**Exit criteria:**

- SDK unpacked on a clean Windows x64 VM lacking Rust/Cargo/MSVC/Windows SDK
  builds and runs console programs; no network needed.
- No `%TEMP%/noctivue-target-cache`, no `~/.cargo` growth, no `Cargo.lock`;
  build leaves only program output/debug artifacts.
- Linked exe import table contains only expected DLL imports; `/NODEFAULTLIB`
  + custom entry verified; GUI/Console subsystem works.
- Two deterministic builds byte-identical (or documented reproducible output
  with map/PDB options off).

### Phase 4 — GUI, foreign runtime, and optional components

**Goal:** Either finish the Windows GUI port for the 1.0.0 claim or ship it as
an explicit compatibility component; port optional components behind features.

Scope (priority order):

1. Decide GUI 1.0 scope based on Phase 1/2 progress. Port platform-neutral GUI
   helpers (scroll/gesture/animation/render offset/text measurement) first;
   differential-test against Rust implementations.
2. Port Windows GUI adapter: window/message loop, painting/GDI/GDI+,
   fonts/text/images, controls/input/IME/HiDPI, widget rendering, teardown.
   Keep `stdlib/gui` ABI contract; stub/defer optional accessibility/Skia
   features clearly or gate them behind features.
3. Port `foreign_runtime` Node bridge if still in scope (process/pipes/threads/
   JSON); otherwise mark optional/deferred. Implement/keep HTTP stubs; network
   layer only if required.
4. Clean-room GUI smoke tests: launch, paint, input, resize/DPI, scroll,
   controls, close, error paths, resource cleanup; performance benchmark.
5. If GUI cannot complete for 1.0: package optional legacy compatibility
   component per §7.4 with explicit docs/footprint, remove it from the core SDK
   claim; schedule Noctivue GUI adapter for next release. Do not silently ship
   both runtimes or mixed ownership ambiguities.

**Exit criteria (if GUI in 1.0):** Windows GUI examples run with Noctivue
runtime only; 101 referenced GUI symbols + required exports ported/tested or
explicitly documented unsupported; no Rust runtime object linked; resource
leak/cleanup tests and perf gates pass.

### Phase 5 — Hardening, performance, portability, cleanup

**Goal:** Stable 1.0.0 release quality and post-1.0 path.

- Benchmark vs Rust baseline and C++ reference workloads; optimize hot paths
  and compiler intrinsics; set regression gates.
- Fuzz/stress allocator, string/list edge cases, ARC, atomics/sync, Unicode
  conversion, C ABI fixtures, malformed inputs; sanitizer-like debug modes.
- Finish ABI/status/docs updates (`website/docs/reference/status.md`,
  `gaps.md`, language docs for new attributes/intrinsics, `DEVELOPMENT.md`,
  `trial/RUNTIME_ABI.md` / machine manifest, SDK README).
- Remove deprecated Rust runtime build path/code only after a release cycle of
  parity evidence; keep archived source/reference tag for differential tests.
- Plan post-1.0: pure-Noctivue PE linker (if using lld-link), Linux/macOS/Android
  via G12, generic traits/closures ergonomics, stdlib package adapters.

**Effort/risk:** ongoing; GUI + optional foreign bridge is the largest schedule
risk. For a small team, splitting “core runtime + direct linker for 1.0.0”
from “full GUI parity” is the difference between a credible release and a
stalled rewrite.

### Dependency/effort summary

| Workstream | Relative size | Key dependencies | Could parallelize? |
|---|---|---|---|
| Phase 0 bootstrap spike | S–M | None | Starts immediately |
| G1 runtime profile | S–M | Parser/typechecker/NIR | With G2 |
| G2 pointer/raw memory | S–M | NIR + backend | With G1 |
| G3 C ABI/layout | L | G2, shared layout module | Backend/ABI specialist |
| G4 statics/TLS, G5 atomics | M each | G3 for data relocs; backend | Parallel |
| G6/G10 entry/cfg/target | M | G1/G3 | Parallel |
| G7 sections/linker | L | Phase 0 spike decisions | Linker specialist |
| Core runtime port | M–L | G1–G5 + G7 archive | After P1 subset |
| GUI port | XL | All core, G8, GUI design | After P1/G2 |
| Foreign/network optional | M | process/pipe/socket layer | After core |
| Testing/perf/docs | M–L | Each phase | Continuous |

## 12. Risks and mitigations

| Risk | Likelihood/Impact | Mitigation |
|---|---|---|
| GUI port (138 exports, Win32/GDI+/IME/HiDPI/Skia/accessibility) consumes the 1.0 schedule | High / High | Scope core runtime + direct linker first; choose explicit GUI scope; use optional compatibility component if needed; port platform-neutral/helper modules before OS adapter; never claim full parity until tested |
| Compiler/runtime hidden libc/compiler-rt calls (`memcpy`, `_chkstk`, `__security_cookie`, unwind helpers) make `/NODEFAULTLIB` fail or cause release-only crashes | High / High | Phase 0 audit; unresolved-symbol gate on runtime objects; lower/implement helpers in Noctivue; stack-probe and aggregate-copy tests; test debug/release/clean VM |
| C ABI aggregate/layout classification mismatch (Windows x64 by-value structs, unions, alignment, bool/wchar sizes) | High / High | Shared layout/ABI module used by typechecker + all backends; compile-time layout asserts; ABI fixtures and real Win32 API tests; independent reference tooling in dev CI only |
| Float formatting / trap messages / exit codes drift from interpreter/VM/Rust runtime | Medium / Medium | Differential corpus; define contract across backends; allow time for shortest-roundtrip float formatter; preserve exact trap exit code and test depending messages |
| Pointer provenance/arithmetic/round-trip bugs or optimization miscompiles | Medium / High | Explicit provenance rules; O0/O2 tests; pointer-roundtrip and alias tests; avoid relying on UB-like patterns; fuzz raw helpers |
| Atomics/thread synchronization bugs (memory ordering, wait/wake, deadlocks, cross-thread handles) | Medium / High | Start with small documented primitives; use Win32 wait primitives; stress tests; conservative SeqCst where unsure; clear single-thread contracts for GUI/handle tables |
| `lld-link`/import-library packaging requires Windows SDK or unlicensed files; clean-machine build fails | Medium / Medium | Generate minimal import libs from allowlist; test on VM without Windows SDK; track LLVM license/notices; optional pure-Noctivue PE linker later |
| PE details (unwind `.pdata`/`.xdata`, TLS directory, base relocs, stack reserve, subsystem/entry) wrong in custom linker or no-CRT path | Medium / High | Use mature `lld-link` for 1.0.0; test crash/debugger behavior; start no-unwind/leaf checks; explicit entry/subsystem tests; do not ship custom linker until mature |
| Circular bootstrap / compiler cannot compile its runtime cleanly | Medium / Medium | Strict runtime-free profile; compile runtime with existing `noct` binary (no self-hosted compiler needed); tiny Phase 0 spike; unresolved symbols gate |
| Ambiguous ownership/freeing across ABI/legacy bridge; leaks or use-after-free | Medium / High | Preserve v1 leak/lifetime semantics until ABI v2; explicit ownership docs; slab/generation handles; debug allocator; do not free compiler-owned values; isolate optional compatibility DLL boundary carefully |
| Existing libraries/scaffolds mistaken for runtime dependencies; duplicate/conflicting implementations later | Medium / Medium | Document dependency audit; keep kernel in runtime package; add package-status CI; implement adapters above runtime; update READMEs statuses |
| Backend mismatch (Cranelift vs LLVM) as intrinsics/attributes grow | Medium / Medium | Shared NIR/ABI/layout layer; conformance tests run both backends; keep LLC/LLVM experimental until passing; document supported backend |
| Unrelated active work in tree gets disturbed during implementation | Medium / Medium | This report changes no source; implementation should isolate changes and preserve existing modified/untracked files (e.g., LLVM/UI/A11y work, `DEVELOPMENT.md`, `trial/RUNTIME_ABI.md`) |
| Performance claims outrun measurements; C++ comparison unfair/misleading | Medium / Medium | Predefined benchmarks and stable CI environment; publish raw results/methodology; target no regression first; compare current Rust baseline and equivalent C++ only with caveats |
| Scope creep from nice-to-have language features (trait objects, generic impls, closures, cross-platform) | Medium / Medium | Keep G11 and non-Windows G12 out of 1.0 critical path; manual concrete code suffices; gates per phase |

---

## 13. Project impact

### 13.1 By area

| Area | Impact |
|---|---|
| **Compiler front end** | New attributes/configuration: runtime-free profile, `repr(C)` unions/packed/align, `link_name`/`export_name`/`link_section`, `cfg`/features, const assertions, pointer arithmetic semantics. Parser/typechecker/module/package-graph changes. Existing programs largely unaffected (additive features, except any documented pointer behavior/exit-code alignment). |
| **NIR** | New ops/metadata: raw load/store/volatile/alignment, pointer add/diff/cast, atomics/fences, globals/statics/TLS/constant data, intrinsics (`memcpy`/`memset`/offset_of/tls/syscall), explicit import/export/link/section attributes, aggregate C ABI signatures, target config. Must remain serializable/deterministic for object metadata and tests. |
| **Backends (Cranelift/LLVM)** | Shared target/layout/C ABI classifier, aggregate type lowering/return conventions, real globals/relocations/TLS, atomics, pointer operations, runtime-free import suppression, per-function sections/COMDAT, no hidden helper calls. Two backends double ABI work unless LLVM is explicitly out of 1.0.0 shipping scope. |
| **Compiler tests** | Big expansion: pointer/round-trip, layout/ABI torture, statics/TLS, atomics, cfg, entry/subsystem, object symbol/import audits, differential outputs, no-unexpected-helper-symbol checks. |
| **CLI (`noct-cli`)** | `cmd_build.rs` native path rewritten to direct compile/link runtime archive, remove Cargo staging and shared `noctivue-target-cache`, add subsystem/debug/map/emit/target flags, clean linker diagnostics, runtime manifest resolution/version check; keep `NOCT_RUNTIME_NATIVE` as dev object/archive override. `noct sdk info`/packaging commands benefit. |
| **Rust `runtime-native`** | Becomes the differential oracle/baseline during migration, then deprecated and eventually removed from the SDK (archived for reference if useful). `foreign_runtime`, GUI, tests must be ported or explicitly bridged. Existing Rust API tests (`abi_contract.rs`, modified in tree) must migrate to the Noctivue runtime or compare both during transition. |
| **SDK packaging (`tools/package-sdk`)** | Removes Rust runtime source/Cargo dependency (and its claim that hosts need Cargo + C linker); stages Noctivue runtime archives, ABI manifest, bundled linker/import libs, notices; adds clean-VM smoke test, deterministic build verification, size budgets, updated `sdk.json`/README. |
| **User-visible footprint** | Users no longer download/build a Cargo registry (~1 GB here), per-user temp target cache (~6 GB here), or consume repository target caches to build Noctivue programs; no Rust/C/MSVC toolchain required. SDK stays modest (tens of MB dominated by `noct.exe`/LSP/linker), runtime archive is tiny compared with the Rust runtime staticlib; build output is program exe/PDB/map only. Developers building the compiler itself still use Cargo/Rust. |
| **Standard library** | Should use the new runtime primitives rather than implicit Rust assumptions: native `list_append_builtin` support, `io/stdin.nv`/`stderr.nv`, `fs/directory` native `Result`/list lowering, `strings/ffi` cleanup, `collections`/`strings` reserved headers. GUI stdlib remains ABI-compatible if exports preserved. |
| **`libs/` and `stdlib/packages`** | No immediate dependency changes for bootstrap, but status/docs must stop implying scaffolds/models are native implementations. After runtime primitives land, add OS-backed adapters to environment/process/clock/sync/net/random packages, wire `cli-arguments` to argv, `structured-logging` to stderr/log sink, and consider rationalizing the 956 identity scaffolds/58 empties. Reuse pure packages (`json`, `path`, etc.) above the managed runtime. |
| **Docs** | Update `website/docs/reference/status.md`/`gaps.md` (pointer arithmetic/round-trip, aggregates, unions, statics, atomics, cfg, runtime profile, exit codes), language reference/FFI docs, `DEVELOPMENT.md`, `trial/RUNTIME_ABI.md`, `trial/README.md`/FINDINGS status, SDK README, release notes/migration notes. Correct stale claims in trial findings. |
| **CI/testing** | Add Windows x64 clean-VM SDK test, ABI manifest/export/layout gates, no-CRT/import audit, differential tests vs interpreter/VM/Rust baseline, GUI smoke/perf tests (if GUI in scope), deterministic build check, package status check for libs/stdlib. |
| **Contributors/community** | Contributions to the runtime become Noctivue code; compiler work remains Rust. Need docs explaining bootstrap profile, shared ABI module, adding exports/intrinsics safely, and the Windows x64 1.0 target scope. |
| **Release expectations** | 1.0.0 can credibly claim a self-hosted **core** runtime and a Rust/C-toolchain-free Windows x64 SDK build pipeline. Full cross-platform/GUI/optional-feature parity must be described according to what actually ships; don't overclaim. |

### 13.2 Compatibility and migration impact

- **Language additions are mostly additive**, but pointer arithmetic/round-trip
  fixes change currently wrong behavior (intended bug fixes) and aggregate C ABI
  broadens accepted signatures; existing valid code should continue to compile.
- **Exit-code/main semantics** must be changed across interpreter, VM, and
  native together if `main -> Int` is adopted; this is a language decision, not
  a native-only tweak. If not adopted, add explicit `exit(code)` and keep
  `noctivue_entry` using 0 for Unit main.
- **ABI v1 stays stable** for existing generated objects/tests during
  transition; new compiler features (real statics, direct slices/structs) should
  not require breaking the 43-symbol contract until a versioned v2 manifest is
  agreed. Keep compatibility shims where needed.
- **SDK packaging break is intentional**: once direct linking is default, remove
  `Cargo.toml`/`Cargo.lock`/`build.rs` shim generation and the Rust runtime
  source from the SDK. Provide a clear release note and verify no `noct`
  workflow still depends on Cargo/MSVC. Decide whether a developer-only legacy
  path is kept one cycle; do not ship it in the 1.0.0 SDK.
- **Users of GUI apps** need an explicit statement: either Windows GUI has been
  ported/tested, or the optional compatibility component is required and has a
  separate footprint/requirements. Avoid a silent regression when Cargo/MSVC is
  removed.

### 13.3 Current-tree impact

No repository source was modified for this report. The working tree already
contains unrelated modifications/untracked work (`CONTRIBUTING.md`,
`compiler/src/backends/llvm.rs`, `compiler/tests/llvm_smoke.rs`,
`examples/ui_engine_reference/lib/main.nv`, `runtime-native/tests/abi_contract.rs`,
several `stdlib/gui/*.nv` files, `tests/stdlib_test.rs`, `trial/RUNTIME_ABI.md`,
untracked `DEVELOPMENT.md`, and `trial/noctivue-UI-engine/`). Any future
implementation must preserve those changes and coordinate with the LLVM/UI/
accessibility workstreams rather than reverting them.

## 14. Evidence appendix and source map

### 14.1 Measurements taken in this checkout

| Measurement | Value |
|---|---:|
| `runtime-native/src` Rust files | 18 |
| Rust runtime source bytes | 641,000 |
| Largest Rust files | `gui_windows.rs` 163,154 B / 5,117 lines; `gui_native.rs` 153,071 B / 4,616 lines; `gui_gesture.rs` 50,373 B; `skia_backend.rs` 46,493 B; `lib.rs` 44,648 B / 1,209 lines |
| Total `noctivue_*` C exports | 186 |
| `noctivue_rt_*` exports | 46 (41 in `RUNTIME_IMPORTS` + 5 extra: `string_to_cstr`, `cstr_free`, `str_from_str`, `div_by_zero`, `strlen`) |
| `noctivue_gui_*` exports | 138 |
| `noctivue_dashboard_*` exports | 2 |
| `RUNTIME_IMPORTS` rows | 43 (41 `noctivue_rt_*` + 2 dashboard) |
| `stdlib/gui/*.nv` files | 35 |
| `stdlib/gui` `extern "C"` declarations | 105 declarations, 101 distinct names |
| `stdlib/gui` externs by file | `windows.nv` 45, `scroll.nv` 22, `accessibility.nv` 10, `gesture.nv` 10, `motion.nv` 8, `text.nv` 6, `render_offset.nv` 4 |
| `libs/` top-level package dirs | 1,033 |
| `libs/` empty packages | 58 |
| `libs/` identity scaffolds | 956 (meta files + 3 `.nv` identity modules; no API implementation) |
| `libs/` real packages | 19 (`cbor`, `csv`, `data-model`, `gui`, `json`, `json-patch`, `json-path`, `json-pointer`, `json-schema`, `json5`, `msgpack`, `ndjson`, `protobuf`, `semver`, `terminal`, `toml`, `tsv`, `xml`, `yaml`) |
| `libs/gui` subpackages | 34 |
| `libs/gui` files / `.nv` / bytes | 686 / 560 / 2,457,564 |
| `stdlib/packages` packages | 77 |
| `stdlib/packages` `.nv` files | 841 |
| Repository `target/` | 55,394.6 MB / 153,661 files |
| `%TEMP%\noctivue-target-cache` | 6,073.3 MB / 5,443 files |
| `~/.cargo/registry` | 1,037.3 MB / 50,690 files |
| Staged SDK (`target/sdk/noctivue-0.0.1-x86_64-pc-windows-msvc`) | 51.31 MB / 1,204 files |
| Staged `runtime-native` source | 0.24 MB |
| Debug `noct.exe` / release `noct.exe` | 39.62 MB / 10.95 MB |
| Debug `noctivue-lsp.exe` | 9.49 MB |

Workspace facts: `cranelift-codegen = "0.135.1"` and
`cranelift-object = "0.135.1"`; `runtime-native` mandatory dep `serde_json`
(used only by `foreign_runtime.rs`), optional `wasmtime = "=51.0.0"`,
`skia-safe 0.159.0`, `glutin 0.32`, `raw-window-handle 0.6.2`,
`accesskit 0.25.2`; default features empty. Windows target uses
`windows-sys 0.61.2` with features listed in §2.1.

### 14.2 Current source and documentation consulted

- `runtime-native/Cargo.toml`, `runtime-native/src/lib.rs`,
  `runtime-native/src/gui_windows.rs`, `runtime-native/src/gui_native.rs`,
  `runtime-native/src/foreign_runtime.rs`, other `runtime-native/src/*.rs`,
  and `runtime-native/tests/abi_contract.rs` (modified in current tree).
- `compiler/src/backends/mod.rs` (C ABI type checks),
  `compiler/src/backends/cranelift/abi.rs` (runtime import table and hosted-link
  rule), `compiler/src/backends/cranelift/driver.rs` (target/entry/freestanding
  validation), `compiler/src/backends/cranelift/lower.rs` (pointer/cast/static/
  ARC/aggregate lowering), `compiler/src/backends/llvm.rs` (in-progress LLVM
  backend, modified in current tree), `compiler/src/backends/planner.rs`,
  `compiler/src/nir/instr.rs`, `compiler/src/nir/module.rs`,
  `compiler/src/typeck/mod.rs`.
- `noct-cli/src/cmd_build.rs` (Cargo shim generation, runtime resolution,
  symbol rooting, shared target cache, freestanding/object/Android paths).
- `tools/package-sdk/package-sdk.ps1`, `tools/package-sdk/README.md`.
- `trial/README.md`, `trial/FINDINGS.md`, `trial/findings1.md` (earlier probes;
  checked against current code), `trial/RUNTIME_ABI.md` (modified in tree),
  `trial/probes/`, `trial/noctivue-UI-engine/` (untracked UI work, not touched).
- `DEVELOPMENT.md` (untracked workspace architecture doc).
- `website/docs/reference/status.md`, `website/docs/reference/gaps.md`,
  `website/docs/language/pointers-and-unsafe.md`, `c-interop.md`, and related
  language docs.
- `stdlib/gui/README.md` and `stdlib/gui/*.nv` (105 externs / 101 names),
  `stdlib/collections/list.nv`, `stdlib/io/stdin.nv`/`stderr.nv`,
  `stdlib/strings/ffi.nv`, `stdlib/fs/directory.nv`, `stdlib/packages/`
  READMEs/source, `libs/gui` READMEs/structure, and sampled identity/empty
  `libs/` packages.
- Current working tree status confirms unrelated modifications/untracked work
  listed in §13.3; none were reverted or altered.

### 14.3 Known stale claims and documentation drift

- `trial/findings1.md` reportedly claims `main` exit-code propagation works,
  but current `compiler/src/backends/cranelift/driver.rs` still exports
  `noctivue_main` as `() -> ()` and `cmd_build.rs`'s generated shim exits 0.
  Treat the current source as authoritative; fix the findings after the
  language-level exit-code contract is decided.
- Earlier status/finding files may say pointer arithmetic/C ABI/aggregates work
  or fail differently than current source; `website/docs/reference/status.md`
  and `gaps.md` are the user-facing ledger and should be updated when each G
  item lands.
- `tools/package-sdk/README.md` explicitly records the current Cargo/C-linker
  requirement; update it only when the SDK build path actually changes.
- `libs/` identity scaffold READMEs describe intended package domains; they
  are not evidence of implemented capability. The audit in §6 should be kept
  current (or enforced by CI).

---

## 15. Final recommendation

1. **Approve the rewrite as a two-layer program, not a blind 186-export
   translation.** For SDK 1.0.0, commit to:
   - the **core runtime** (43-row ABI contract + 5 extra exports + 2 dashboard
     hooks) written in Noctivue;
   - the **direct compile/link path** (prebuilt COFF runtime archives + bundled
     lightweight linker + generated minimal Win32 import libs, no Cargo,
     rustc, MSVC, or CRT needed by SDK users);
   - an explicit **GUI scope decision**: port the required Windows adapter
     before release or ship an optional compatibility component and state it
     clearly.

2. **Start with Phase 0** (runtime-free profile + pointer/extern/entry +
   tiny kernel object + `lld-link` `/NODEFAULTLIB` executable on a clean Windows
   VM). Do not start by porting `gui_windows.rs` or chasing all 186 exports.
   The first milestone should prove no hidden CRT/compiler-rt dependency and no
   Cargo involvement.

3. **Invest in the shared compiler foundations first:** pointer model/round-trip,
   complete C ABI/layout + unions/packed/aligned, real statics/TLS, atomics,
   cfg/targets, and per-function COMDAT/archive/import metadata. These unlock
   both the core runtime and a maintainable GUI port.

4. **Keep ABI v1 stable during migration** and make behavior parity visible:
   differential outputs/traps/exit codes vs interpreter, VM, and current Rust
   runtime; machine ABI manifest and layout assertions; COMDAT/selective archive
   linking so unused GUI/optional code isn't pulled in.

5. **Do not depend on existing `libs/` or `stdlib/packages` for bootstrap.**
   They are models, pure managed libraries, or empty/identity scaffolds; none
   supplies allocator, C ABI, statics/TLS, atomics, OS I/O, or GUI adapters.
   Implement the kernel/platform layer inside the runtime, then add OS-backed
   adapters and reuse pure packages (`json`, `path`, etc.) above it.

6. **Adopt performance gates and clean-VM SDK acceptance as release criteria.**
   Target no regression vs current Rust runtime, then improve with direct
   statics, slab handles, arena/fast allocators, buffered I/O, intrinsic/inline
   fast paths, and GUI allocation avoidance. Compare to C++ only on published
   equivalent workloads; treat “beat C++” as benchmark-driven, not marketing.

7. **Preserve the current working tree's unrelated changes** and coordinate
   LLVM/UI/accessibility workstreams. Only the new report file was added by this
   research; source changes should proceed phase-by-phase with the exit criteria
   above.

**Bottom line:** A Noctivue-written `runtime-native` for SDK 1.0.0 is feasible
for the core ABI and the new build/link path. Full GUI/platform parity in
Noctivue is also feasible in principle but is a staged project, not a 1.0.0
prerequisite; the biggest deliverables are the systems language/compiler
features in §5, a direct-link toolchain that removes Cargo/MSVC/CRT from the
SDK, and a clean separation between the bootstrappable kernel runtime and the
optional GUI/platform adapters.

