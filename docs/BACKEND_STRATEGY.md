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

| Area | Cranelift | LLVM |
| --- | --- | --- |
| Scalars and arithmetic | Integer/float operations, comparisons, conversions, checked integer division/remainder | Integer/float operations, comparisons, conversions, checked integer division/remainder |
| Calls and strings | Direct calls, strings, print, selected scalar host-I/O helpers | Direct calls, strings, print; broader runtime parity remains |
| Control flow | Branch, conditional branch, return, `EarlyReturn`, leading Phi; `Switch` is unsupported | Branch, conditional branch, switch, return and `EarlyReturn`, Phi via predecessor-edge copies |
| Aggregates | Struct, tuple, list, enum tags/payloads, `Option`/`Result`, and `??` on the current fixture subset | Named structs, tuple/list operations, enum tags/payloads, `Option`/`Result` constructors and extraction, `??` coalescing |
| Native FFI | Imports and exported C-callable scalar/pointer functions; C-to-Noctivue and Noctivue-to-C round-trip fixtures | Imports and exported C-callable scalar/pointer functions; C-to-Noctivue and Noctivue-to-C round-trip fixtures |
| Memory and managed mode | Native aggregate memory is supported; explicit stack `Load`/`Store`, closures, and managed ARC instructions are not | Per-value stack slots are used internally; explicit NIR memory ops, closures, and managed ARC instructions are not |
| Object/toolchain | In-process Cranelift object emission | LLVM IR plus external Clang object emission; Clang/LLVM must be installed |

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
cross-target parity remain open.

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
aggregates, and the host C ABI. Cross-target final linking and 32-bit
pointer ABIs remain unsupported.

## Work required for backend completion

1. **Finish Cranelift instruction coverage.** Implement or formally exclude
   the remaining NIR operations (`Switch`, indirect calls,
   explicit stack memory, and closures); verify aggregate layout and
   malformed-CFG handling. Keep unsupported cases named and explicit.
2. **Bring LLVM to NIR parity in slices.** Named structs and tuple/list
   operations are implemented for supported layouts. Enum tags/payloads,
   `Option`/`Result` constructors and extraction, `??`, and `?` propagation
   (`EarlyReturn`) are now covered for the current fixture subset. Explicit
   memory operations and native FFI remain. Differential checks include
   Cranelift only where its current
   driver admits the NIR; capability checks must continue rejecting the rest.
3. **Complete the ABI matrix.** The current scalar/pointer ABI round-trip,
   exported symbol, cross-target object-emission, and host fixed-width
   integer/float paths are implemented. Still add target-aware pointer widths,
   aggregate layout control, callbacks, and cross-target final linking before
   treating ABI behavior as an exit gate.
4. **Prove semantic parity.** Run accepted fixtures through interpreter,
   VM, Cranelift, and LLVM. Cover loops/phis, enums and `Option`/`Result`,
   string behavior, traps, ownership failures, and FFI. Where a backend's
   current capability gate rejects a fixture, record that boundary rather
   than treating it as parity. Tests must execute LLVM artifacts, not merely
   compare generated text.
5. **Verify hosted toolchains.** CI installs Clang on Ubuntu to exercise LLVM
   object emission and end-to-end linking. Add a Windows LLVM/Clang CI leg
   before claiming Windows LLVM support; local absence of Clang is a
   toolchain limitation, not a reason to weaken the gate.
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
