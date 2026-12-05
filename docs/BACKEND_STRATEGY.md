# Native Backend Strategy

## Contract

Cranelift and LLVM are interchangeable native implementations of NIR, not
different language modes. A backend may reject NIR it cannot represent, but
it must never silently change behavior. For supported programs, both backends
must preserve:

- integer, floating-point, boolean, string, aggregate, and enum semantics;
- CFG edges, loop-carried values, returns, and unreachable/trap behavior;
- the native ownership rules and the C ABI/runtime boundary;
- target layout, calling convention, object format, and requested optimization.

The interpreter and NIR VM remain the behavioral oracles. Backend-specific
diagnostics may differ; successful observable behavior and runtime trap
classes must agree.

## Automatic selection

`noct build` defaults to `--backend auto`. The planner checks NIR support
before applying the compilation intent. A backend that cannot lower the
module is not selected just because the intent prefers it.

| Intent | Preferred choice | Current rule |
| --- | --- | --- |
| Development / short-lived / low-latency | Cranelift | Prefer fast compilation when Cranelift supports the module. |
| Performance-critical / compute-intensive / production | LLVM | Choose LLVM only when it supports the module and Clang is available; otherwise use compatible Cranelift and explain the fallback with `--explain-backend`. |
| Backend-specific NIR | Only compatible backend | Use it if its required toolchain is present; otherwise fail with both capability reasons. |
| Benchmark-selected / profile-guided | Measured choice | Until measurements/profile data exist, use Cranelift as the baseline. |
| JIT | Cranelift in the future | Not currently available: today's Cranelift path emits object files, not JIT code. The planner rejects this intent instead of pretending otherwise. |

`--backend cranelift` and `--backend llvm` are explicit overrides and never
fall back. `--intent` expresses the workload; `--release` implies production
intent and requests speed optimization unless an intent is explicitly given.
`--explain-backend` reports the resolved backend and reason.

The planner is capability-first, intent-second, and availability-aware. As
backend coverage expands, its capability checks must stay aligned with the
lowerers. Benchmark-selected policy requires real, reproducible benchmark
results; profile-guided policy requires valid profile data. Neither may be
simulated by a hard-coded backend preference.

## Current implementation boundary

| Area | Cranelift | LLVM | WASM |
| --- | --- | --- | --- |
| Scalars and arithmetic | Integer/float operations, comparisons, conversions, checked integer division/remainder | Integer/float operations, comparisons, conversions, checked integer division/remainder | Numeric constants/arithmetic/comparisons; fixed-width integer normalization |
| Calls and strings | Direct calls, strings, print, selected scalar host-I/O helpers | Direct calls, strings, print on the tested subset; broader runtime parity is not claimed | Direct calls, strings, and print through the provisional host-import ABI |
| Control flow | Branch, conditional branch, return, `EarlyReturn`, leading Phi; `Switch` is unsupported | Branch, conditional branch, switch, return and `EarlyReturn`, Phi via predecessor-edge copies | Branch, conditional branch, switch, return, `EarlyReturn`, Phi via a local-based block dispatcher |
| Aggregates | Struct, tuple, list, enum tags/payloads, `Option`/`Result`, and `??` on the current fixture subset | Named structs, tuple/list operations, enum tags/payloads, `Option`/`Result` constructors and extraction, `??` coalescing | Structs, tuples, lists, and enum/`Option`/`Result` values through linear-memory handles on the supported subset |
| Native FFI / host imports | Imports and exported C-callable scalar/pointer functions; both call directions tested | Imports and exported C-callable scalar/pointer functions; both call directions tested | Provisional `noctivue.host`, memory, string, and I/O imports; `main` and supported scalar source exports are module exports |
| Memory and managed mode | Native aggregate memory is supported; explicit stack `Load`/`Store`, closures, and managed ARC instructions are not | Per-value stack slots are used internally; explicit NIR memory ops, closures, and managed ARC instructions are not | Exported linear memory, UTF-8 string descriptors, and host-allocated aggregate storage; pointers, managed ARC, and explicit NIR memory ops are rejected |
| Artifact/toolchain | In-process Cranelift object emission | LLVM IR plus external Clang object emission; Clang/LLVM must be installed | Self-contained `wasm32` module via `wasm-encoder`; Node validates/executes tests |

These are implementation snapshots, not the final support contract. In
particular, "aggregate support" does not mean every aggregate layout or
managed ownership mode is complete. On 2026-12-03, Clang 23.1.7 on
Windows/MSVC passed LLVM object emission, final linking, and aggregate
execution with matching interpreter, VM, and Cranelift output. This verifies
the current host target, not arbitrary Windows or cross-target triples.
Enum, `Option`, `Result`, and `?` propagation fixtures execute with matching
output across the interpreter, VM, Cranelift, and LLVM. Both native backends
branch on fallible-value tags rather than allocation pointers and lower
`EarlyReturn` as a return from the current function. Broader runtime/ABI and
cross-target parity are not claimed.

Native `extern "C" export fn` definitions preserve ABI visibility through
HIR/NIR and emit externally visible C-callable symbols. Ordinary `export fn`
continues to control module visibility. The initial ABI matrix exercises
64-bit integers, `double`, `_Bool`, 32-bit characters, and pointers in both
directions on the host. `noct build --emit-object[=<path>] --target <triple>`
provides a link-free object path; Clang and Cranelift object emission is
covered for x86_64 Windows, while LLVM also emits AArch64 Linux objects.
The host C ABI matrix also covers `Int8`/`Int16`/`Int32`,
`UInt8`/`UInt16`/`UInt32`, and `Float32` in both directions. These widths
preserve their semantics across the interpreter, VM, Cranelift, LLVM,
aggregates, and the host C ABI. The bounded native ABI v1 and its target
layout are implemented. The M6 supported matrix does not include
aggregate-by-value C ABI signatures or cross-target final linking; both are
explicitly deferred beyond M6, rather than outstanding M6 closure gates.

### Bare-metal profile v1

The separate `--freestanding` object profile currently accepts only
`x86_64-unknown-none` and emits an ELF relocatable object. It skips runtime
import declarations entirely and uses a NIR allowlist for scalar
`Int`/`Bool`/`Unit`, internal calls, local variables, and control flow.
Hosted services, division/remainder traps, strings, managed values,
aggregates, and external functions are rejected. The consumer provides
startup code and calls `noctivue_main`; this profile neither links nor
supplies startup/runtime services. It is not a general no-std native
executable or a claim of support for other embedded targets.

## Work required for backend completion

The broader parity work below is not a list of M6 closure blockers. M6
completion is bounded by the exit criteria in `IMPLEMENTATION_PLAN.md` §10;
unsupported operations remain explicitly rejected.

1. **Cranelift supported subset.** The current M6 supported subset is
   implemented and differentially tested. `Switch`, explicit stack memory,
   and closures remain unsupported and are deferred beyond M6; capability
   checks must continue to reject them clearly.
2. **LLVM parity scope.** Named structs and tuple/list
   operations are implemented for supported layouts. Enum tags/payloads,
   `Option`/`Result` constructors and extraction, `??`, and `?` propagation
   (`EarlyReturn`) are now covered for the current fixture subset. Explicit
   memory operations and broader native FFI parity are not claimed.
   Aggregate-by-value C ABI signatures and cross-target final linking are
   deferred from M6 and are not closure blockers. Differential checks include
   Cranelift only where its current
   driver admits the NIR; capability checks must continue rejecting the rest.
3. **Maintain the native ABI contract.** The bounded scalar/pointer,
   callback, target-aware layout, and repr(C)-by-pointer matrix is implemented.
   Keep unsupported aggregate-by-value and layout cases explicitly rejected;
   aggregate-by-value signatures and cross-target final linking are deferred
   from M6.
4. **Prove semantic parity.** Run accepted native fixtures through interpreter,
   VM, Cranelift, and LLVM; execute supported numeric/control-flow WASM
   fixtures in a WASM runtime. Cover loops/phis, enums and `Option`/`Result`,
   string behavior, traps, ownership failures, and FFI. Where a backend's
   current capability gate rejects a fixture, record that boundary rather
   than treating it as parity. Tests must execute LLVM artifacts, not merely
   compare generated text.
5. **Verify hosted toolchains.** CI installs Clang on Ubuntu to exercise LLVM
   object emission and end-to-end linking, and Node to validate/execute WASM.
   Add a Windows LLVM/Clang CI leg before claiming Windows LLVM support;
   local absence of Clang is a toolchain limitation, not a reason to weaken
   the gate.
6. **Keep the planner honest.** Each backend publishes a support check that
   agrees with its lowerer. Automatic selection may fall back only when the
   preferred backend lacks a required capability/toolchain; explicit
   requests must surface errors instead.

## Profile-guided direction

Profile-guided optimization is a later stage, after parity and stable
release builds. First collect per-function execution counts using a stable
profile identifier tied to source/NIR fingerprint and target. Reject stale or
incompatible profile data. Use the profile initially to choose LLVM
optimization effort for hot functions while keeping cold code cheap; only
consider mixing backends per function after cross-backend calls, symbol
visibility, and artifact linking have explicit contracts. Benchmark the
instrumented and optimized builds against representative workloads before
letting profile data influence automatic selection.
