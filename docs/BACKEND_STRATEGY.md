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
| Control flow | Branch, conditional branch, return, leading Phi; `Switch` and `EarlyReturn` are unsupported | Branch, conditional branch, switch, return, Phi via predecessor-edge copies; `EarlyReturn` is unsupported |
| Aggregates | Struct, tuple, and list are admitted by the current driver; enum, `Option`, and `Result` lowering exists but remains fenced by the driver | Named structs, tuple/list operations, enum tags/payloads, `Option`/`Result` constructors and extraction, `??` coalescing |
| Native FFI | Direct extern calls are represented; ABI round-trip coverage and remaining ABI/runtime surface are still exit work | Direct calls can be represented in LLVM IR; ABI round-trip, linker, and parity coverage remain |
| Memory and managed mode | Native aggregate memory is supported; explicit stack `Load`/`Store`, closures, and managed ARC instructions are not | Per-value stack slots are used internally; explicit NIR memory ops, closures, and managed ARC instructions are not |
| Object/toolchain | In-process Cranelift object emission | LLVM IR plus external Clang object emission; Clang/LLVM must be installed |

These are implementation snapshots, not the final support contract. In
particular, "aggregate support" does not mean every aggregate layout or
managed ownership mode is complete. On 2026-12-03, Clang 23.1.7 on
Windows/MSVC passed LLVM object emission, final linking, and aggregate
execution with matching interpreter, VM, and Cranelift output. This verifies
the current host target, not arbitrary Windows or cross-target triples.
Enum, `Option`, and `Result` fixtures now execute with matching output across
the interpreter, VM, Cranelift, and LLVM. Both native backends branch on the
fallible value's tag rather than its non-null allocation pointer. LLVM and
Cranelift `EarlyReturn` (`?` propagation) remain unsupported, so `?` parity is
not claimed.

## Work required for backend completion

1. **Finish Cranelift instruction coverage.** Implement or formally exclude
   the remaining NIR operations (`Switch`, `EarlyReturn`, indirect calls,
   explicit stack memory, and closures); verify aggregate layout and
   malformed-CFG handling. Keep unsupported cases named and explicit.
2. **Bring LLVM to NIR parity in slices.** Named structs and tuple/list
   operations are implemented for supported layouts. Enum tags/payloads,
   `Option`/`Result` constructors and extraction, and `??` are now covered.
   `?` propagation (`EarlyReturn`), explicit memory operations, and native
   FFI remain. Differential checks include Cranelift only where its current
   driver admits the NIR; capability checks must continue rejecting the rest.
3. **Make ABI behavior an exit gate.** Exercise C calls in both directions,
   including integer widths, floats, booleans/chars, symbol visibility,
   runtime imports, target triples, and final linking on supported platforms.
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
