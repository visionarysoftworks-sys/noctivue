# IMPLEMENTATION_PLAN.md — Implementation Plan

**Status:** Proposed sequencing. This is the actionable build order
referenced from ROADMAP.md's milestone *definitions* — ROADMAP.md says
*what* M0–M3 and the UI track contain; this document says *in what
order, with what exit criteria, starting from nothing*.

## 1. Sequencing Principle

Each phase below must produce something runnable/testable before the
next phase begins. No phase should be started because it's
"architecturally next" if the previous phase's exit criteria aren't
met — this plan exists specifically to stop scope creep back into
excluded M0 features (async, ARC, native codegen, macros — ROADMAP.md
§1) before the foundation is solid.

## 2. Phase 0 — De-risk the Core Syntax Question

**Goal:** validate the colon-block disambiguation algorithm
(COMPILER_ARCHITECTURE.md §4) before committing the parser to it.

**Work:**
- Write the adversarial test cases already flagged in DECISIONS.md
  Issue 1/2 as `.nv` fixtures (`tests/fixtures/ambiguous_decls/`),
  including the `Splash: loading_screen()`-style cycle case.
- Hand-simulate (or throwaway-prototype) the parser-produces-`bare_decl`
  → resolver-classifies-by-shape algorithm against every fixture.
- Confirm the "declaration classification cycle" compile-error path
  (COMPILER_ARCHITECTURE.md §4) is actually reachable and reasonable,
  not just theoretical.

**Exit criteria:** every fixture in `ambiguous_decls/` either
classifies unambiguously or produces the defined cycle error — no case
falls through to undefined behavior. If a fixture reveals the algorithm
doesn't work, that's a DECISIONS.md amendment *now*, not a Phase 1 bug.

**Does not require:** any actual lexer/parser code — this can be done
as a design exercise or a minimal standalone prototype.

## 3. Phase 1 — M0: Core Language + Interpreter

Matches ROADMAP.md's M0 definition exactly; this section is the
internal build order within it.

**Work, in order (SCAFFOLD.md §2/§4 for directory mapping):**

1. **Lexer** (`compiler/src/lexer/`) — UTF-8, tokens, INDENT/DEDENT
   offside-rule pass (SYNTAX.md §10.1). Test against files with mixed
   valid/invalid indentation to confirm the "hard compiler error, never
   a guess" rule (LANGUAGE_SPEC.md §2) actually holds.
2. **Parser** (`compiler/src/parser/`) — the EBNF in SYNTAX.md §10,
   producing `bare_decl` nodes per the Phase 0 result. Keep it strictly
   context-free; if you find yourself wanting to peek at identifier
   casing to resolve a grammar decision, that's a signal Phase 0's
   algorithm needs revisiting, not a shortcut to take.
3. **AST + Name Resolution** (`compiler/src/ast/`, `resolver/`) —
   struct/function/component classification lands here
   (`resolver/classify.rs`).
4. **Basic type checker** (`compiler/src/typeck/`) — local inference
   only (TYPE_SYSTEM.md §13); function signatures fully annotated,
   no whole-program inference.
5. **Tree-walking interpreter** (`interp/`) — operates on typed
   AST/HIR directly; no NIR yet.
6. **CLI wiring** (`noct-cli/`) — `noct run`, `noct test`.
7. **Structured diagnostics + AST dump** — `noct diagnostics --json`,
   `noct ast --json` (AI_TOOLING.md §2), built alongside each stage
   above, not retrofitted (COMPILER_ARCHITECTURE.md §6).

**Exit criteria:**
- `examples/dashboard.nv`'s non-UI subset (structs, functions, `enum`,
  `match`, `Result`/`Option`, `?`) lexes, parses, resolves, type-checks,
  and interprets correctly.
- `tests/fixtures/` covers structs, functions, enums+match,
  result/option, and the Phase 0 ambiguous-declaration cases, each with
  a golden AST/diagnostics JSON.
- `noct ast --json` and `noct diagnostics --json` are stable enough that
  a second tool (even a throwaway script) can consume them without
  parsing human-readable text.

**Explicitly excluded** (ROADMAP.md §1): UI, package registry, native
compilation, LLVM, Cranelift, async, ARC, full managed runtime, macros,
advanced sandboxing.

## 4. Phase 2 — M1: NIR + Bytecode VM

**Preconditions:** Phase 1 exit criteria met.

**Work:**
1. Design NIR's concrete instruction set (NIR.md §4) — this is where
   NIR.md stops being deliberately underspecified and gets frozen
   enough to implement against.
2. Lower typed AST/HIR → NIR.
3. Build a bytecode VM consuming NIR (faster iteration than jumping
   straight to Cranelift).
4. Validate the single-IR, mode-tagged approach (NIR.md §2,
   DECISIONS.md Issue 6) — confirm native vs. managed lowering rules
   diverge only in *lowering*, not in instruction shape, before this is
   load-bearing for the rest of the compiler.
5. Begin async lowering design (CONCURRENCY.md §7) against real NIR,
   now that SSA exists to lower into.
6. Decide `interp/`'s fate (SCAFFOLD.md §3, Open) — retire it in favor
   of the NIR-based VM, or keep it as a differential-testing oracle.

**Exit criteria:**
- Same Phase 1 test fixtures pass through NIR + VM with identical
  observable behavior to the Phase 1 interpreter (differential test).
- Adversarial disambiguation fixtures from Phase 0 still hold under
  NIR lowering (no new ambiguity introduced by mode-tagging).

**Completion record (M1):** met, with receipts.
- Differential coverage: `noct-cli/tests/differential.rs` (22 CLI
  cases — byte-identical stdout, exit codes, stderr over `run` vs
  `run-vm`, incl. print-ordering, `??` short-circuit observability,
  `?`/`Err` propagation, match dispatch, loops, fixtures) and
  `compiler/src/nir/vm_tests.rs` (10 unit cases incl. the single-IR
  mode-tag shape test). All `#[ignore]`d repros resolved and un-ignored.
- `interp/` fate: **kept as differential-testing oracle** (see
  `interp/src/lib.rs` header) — closes the Open item, retires nothing.
- Instruction set frozen in NIR.md §4 (with the §4.1 lowering
  discipline and §5 async-validation outcome recorded there).
- Known boundaries carried forward, not hidden: runtime-failure stderr
  *text* parity (HIR has no spans for the VM to cite — needs unified
  runtime diagnostics); builtins beyond `print` unrepresentable (loud
  `UNRESOLVED`, never silent); nested-variant/literal match
  subpatterns rejected loudly; `break`/`continue` lowered (E0205 outside
  loops, value-discard warning; labeled breaks still open);
  match-guard `Bool` unchecked by typeck (all in NIR.md §6).

## 5. Phase 3 — M2: Native Compilation (Cranelift)

**Preconditions:** Phase 2 exit criteria met.

**Work:**
1. Real ownership/borrow enforcement (MEMORY_MODEL.md §2) — this is
   where "mostly compile-time, minimal runtime cost" native mode
   actually needs to exist, not just be type-checked loosely as in M0.
2. NIR → Cranelift lowering (`compiler/src/backends/cranelift/`).
3. `runtime-native/` — allocation, I/O, concurrency scheduler
   (RUNTIME.md §2).
4. `noct build` in `noct-cli/`.

**Exit criteria:**
- `examples/dashboard.nv`'s non-UI subset compiles to a native binary
  and produces identical output to the Phase 1/2 interpreter/VM paths.
- A basic FFI round-trip (FFI.md) — call one C stdlib function
  (e.g., `strlen`) — works inside `unsafe`.

**Progress note (native milestone complete):** `noct build` lowers native
control flow (`if`, loops, `break`/`continue`, and `match`), ranges and
list iteration, and tuple/struct/list/enum aggregates. Native-mode
ownership checking enforces local move/use-after-move rules with branch
merging and reinitialization; the language has no explicit reference
syntax. Source-level `extern "C"` declarations are validated, foreign
calls require `unsafe`, and the `strlen` round-trip is covered. The
dashboard non-UI fixture now builds and passes interpreter/VM/native
differential checks, including `Option<User>` merging through `None`.
Entry convention: source `main` becomes `noctivue_main() -> ()`; its
return value is dropped like the interpreter drops it (exit 0 on
success). Evidence: `compiler/tests/native_smoke.rs` and
`noct-cli/tests/native_build.rs`. The M2 exit criteria above are met;
managed-mode Cranelift lowering remains out of scope.

## 6. Phase 4 — M3: Stdlib + Package Manager + Testing + Formatter + LSP

**Preconditions:** Phase 3 exit criteria met.

**Work:**
1. `stdlib/` — collections, string/FFI boundary helpers (FFI.md §7),
   error-handling conventions (ERROR_HANDLING.md §6).
2. Package manifest format finalized (TOOLCHAIN.md §3, currently Open)
   and `noct add`/lockfile generation implemented.
3. `noct fmt` — must losslessly round-trip density levels and block
   forms (SYNTAX.md §§3, 6–7); semicolon-placement behavior per
   DECISIONS.md Issue 5.
4. `noct lint` — default-on structural rules; style-preference rules
   (e.g., concise-vs-explicit) ship default-off (DECISIONS.md Issue 7).
5. `lsp/` and the VS Code integration first (STYLE_GUIDE.md §6.4).
6. `noct doc`.

**Exit criteria:**
- A second developer (not the implementer) can `noct create`, write a
  small non-UI program, `noct test`, `noct fmt`, and `noct build` it
  using only the public toolchain — no direct compiler-crate access.
- Package signing/integrity hashing in place *before* any public
  registry launch (TOOLCHAIN.md §3 — this is a hard precondition, not
  a nice-to-have).

## 7. Phase 5 — M4: Networked & Data-Backed Applications

**Preconditions:** Phase 4/M3 exit criteria met — stable stdlib,
package manager, `noct test`/`noct fmt`, and LSP, per a second
developer using only public tooling.

**Work:**
1. **Production async I/O** — harden the async runtime from Phase 2/
   CONCURRENCY.md §7 for real non-blocking sockets and an executor
   suitable for concurrent request handling, not just single-task
   await chains.
    - *Amendment 2026-09-26 (rescoped, not reordered):* the
      "executor suitable for concurrent request handling" is
      delivered as one OS thread per connection/task with
      worker-private interpreters/VMs (the `for_task` precedent),
      proven by the §5 load harness (16×128, zero failures, zero
      leak deltas). Real non-blocking sockets and `async fn` stay
      Deferred to M5 (DECISIONS.md:70-72); the blocking-threads
      floor with at-least sleep timing is the M4 runtime
      (`docs/PHASE5_PRODUCTION.md` §§2–3). Rationale: the exit
      criteria demand concurrent *correctness*, not a specific
      mechanism; the executor (with cancellation, non-blocking
      timers, and multiplexed pools) is M5 work with its own exit
      criteria (CONCURRENCY.md §4/§7), and inventing one in M4
      would strand the reference app on an interim API.
2. **`net.http`** — HTTP client and server in stdlib (HTTP/1.1 first;
   HTTP/2 as stretch), plus TLS via an FFI binding to a vetted C
   library (FFI.md §6 boundary discipline applies: the `unsafe`
   surface is isolated and audited, not scattered through user code).
3. **Serialization** — JSON as a first-class stdlib type, with a
   `Serialize`/`Deserialize` derive story. This needs a narrowly-scoped
   derive mechanism; record the scoping decision as its own ADR rather
   than reopening ROADMAP.md's general "macros deferred" stance
   (DECISIONS.md Issue-style entry, amendment process per §2).
4. **Database connectivity** — an FFI-bound driver for at least one
   production database (e.g., a Postgres client library) behind an
   isolated `unsafe` boundary, a thin async query interface, and
   connection pooling. Explicitly not a full ORM at this phase — that's
   ecosystem territory, revisited no earlier than M5.
    - *Amendment 2026-09-26 (same session as item 1):* the reference
      database is SQLite, file-backed (ADR-019); the delivered
      interface is synchronous and blocking, and the Postgres-class
      driver plus the async query interface ride the M5 executor —
      "async" in the item above names the M5 interface, not an M4
      deliverable. Single-statement atomicity is sufficient for the
      reference app; multi-statement transactions arrive with the
      Postgres-class driver as one designed unit (PHASE5 §4).
5. **Config & structured logging** — env var/file-based config loading,
   and a leveled, structured `log` facade with a pluggable sink, both
   in stdlib.

**Exit criteria:**
- A reference application — a CRUD REST API backed by a real database —
  is built end-to-end using only public stdlib and the package manager.
- The reference app handles concurrent requests correctly under a basic
  load test (many concurrent connections) with no crashes, deadlocks,
  or resource leaks.
- Native-mode ownership discipline holds for connection/socket/file
  lifetimes under that load test (verified with a sanitizer or
  equivalent leak-detection pass) — this phase must not quietly
  reintroduce manual-lifetime bugs into what was a compile-time-checked
  guarantee through M0–M3.

## 8. Phase 6 — M5: Production & Enterprise Hardening

**Preconditions:** Phase 5/M4 exit criteria met.

**Work:**
1. **Observability** — metrics (counters/histograms) and distributed
   tracing hooks in stdlib, with correlation IDs threaded through logs;
   export in an OpenTelemetry-compatible format via a blessed package
   rather than mandating a specific vendor in core.
2. **Security hardening** — crypto primitives (hashing, key handling)
   in stdlib alongside M4's TLS; a first cut of capability-based
   sandboxing (TOOLCHAIN.md §7, previously Deferred wholesale — now
   picked up, not necessarily finished); `noct audit` for dependency
   vulnerability scanning; package integrity hashing *and* signing
   (TOOLCHAIN.md §3) fully enforced, not just specified.
3. **Resilience patterns** — retries, timeouts, circuit breakers,
   graceful shutdown/signal handling, and backpressure, as stdlib or
   blessed packages rather than language features (keeps the core
   language minimal, per Principle 9 — these are library concerns).
4. **Deployment** — reproducible cross-compilation targets, static/
   minimal-footprint binaries, official container base-image guidance,
   and health-check/readiness conventions for the reference app.
5. **Testing at scale** — an integration-test harness capable of
   standing up dependent services, mocking/fakes support, a
   property-based testing library, and `noct create --template ci`
   reference CI pipelines.
6. **Stability policy** — a formal SemVer commitment for the language
   and stdlib, plus an LTS/stable-channel policy, recorded as its own
   ADR; this is a governance decision as much as a technical one, and
   is frequently a hard adoption precondition for enterprises.

**Exit criteria:**
- The M4 reference app is deployed through the documented pipeline
  (build → test → containerize → deploy) with metrics and traces
  visible in a standard backend (e.g., an OTel collector plus
  Prometheus/Grafana).
- The app and its dependencies pass `noct audit` cleanly, and package
  signing is enforced end-to-end (not optional) for anything pulled
  from the registry.
- A second team — not the implementers — can onboard onto the
  reference app using only public docs and `noct create` templates,
  mirroring Phase 4's "second developer" bar but for a production
  service rather than a single package.
- Fetched dependency content lives in a global content-addressed
  store (hash-keyed, read-only, atomic placement — TOOLCHAIN.md §3)
  instead of per-project `.noct/cache/` + `.noct/packages/`;
  in-tree `.noct/` holds only build outputs. `vendor/` still builds
  offline, and a manual `noct clean` reclaims the store.

**Status log:**
- 2026-09-26 — the content-store exit criterion above is **met**;
  the rest of Phase 6 is not. Fetched content now lives in the global
  store (`archives/` + `trees/` + `index/` + `points/` under
  `$NOCT_STORE` or the per-OS data home), keyed by the lock's
  `content: sha256:…` hashes, with both halves kept, the archive
  hashed once at fetch, the tree placed atomically and read-only, and
  in-tree `.noct/` holding build outputs only. `vendor/` still builds
  offline and precedes the store in the resolver's search order;
  `noct clean` reclaims the store and the legacy in-tree pair, and
  prints the preserved set. The lockfile format is unchanged: the
  store's own record holds the tree hash the build re-verifies, which
  is what makes a hand-edited extracted tree fail the build instead of
  shipping. Builds may auto-fetch a missing locked dependency but never
  re-resolve; `--frozen` and `--offline` are hard opt-outs. Full
  design, the per-OS root table, the measured warm-path costs and the
  legacy-migration decision are in the dated amendment under
  TOOLCHAIN.md §3. Still open in this phase: the deployment-pipeline,
  audit/signing-enforcement and second-team criteria above.
 - 2026-12-02 — governance and the library half of this phase landed:
   **ADR-028** confirms the SemVer/LTS stability policy (6-month LTS,
   12-month backports; new diagnostic codes are minor), **ADR-029** records
   the `Result<T, String>` / `ErrorInfo` error convention and defers a
   standard trait, and **ADR-030** makes registry signing enforceable via
   `noct audit --require-signed [--trusted-keys <file>]` (CLI tests in
   `noct-cli/tests/audit.rs`). Stdlib M5 surfaces added under
   `stdlib/observability/` and `stdlib/resilience/`, gated by
   `tests/m5_test.rs`. The duplicate ADR-026 numbering was corrected
   (panic/unwind is now ADR-027). The hosted deployment pipeline and
   observability export are now verified below; still open are resilience
   integration in the reference app and second-team onboarding.
- 2026-12-02 — hosted M5 deployment **PASS** (GitHub Actions run
  `46965351622`): the Compose app became healthy, exposed metrics, exported
  an OTLP span received by the collector, and passed collector metrics and
  Prometheus scrape checks. CI run `46965351496` also passed, including
  signed audit and package gates. The independent second-team onboarding
  drill remains open, so M5 is not complete.
- 2026-12-03 — owner-authorized AI-assisted onboarding surrogate **PASS**.
  A separate-context agent followed only the public onboarding docs and
  `noct` CLI in a fresh project under `D:\Projects\Noctivue-M5-Onboarding`.
  It ran the reference app tests, exercised health/items/metrics/traces and
  CRUD requests, added `GET /onboarding`, and verified the new route over
  HTTP. It also created a `noct create --template ci` package and ran its
  tests, formatting, lint, interpreter run, and native Cranelift build/run.
  The agent was not a human second team; the project owner explicitly
  accepted this clean-context AI drill as the available substitute.
  Onboarding exposed a broken generated CI workflow (it assumed the
  generated package was a Cargo workspace) and missing README guidance.
  The template and docs were corrected and the scaffold tests now pin the
  working workflow. Docker was not run locally; the hosted deployment
  evidence above remains the proof for that gate.

## 9. Phase 6.5 — Foundation Reconciliation (Gap Closure Between M5 and M6)

**Preconditions:** Phase 6/M5 content-store exit criterion met (2026-09-26). This phase exists because Phase 7's stated preconditions ("Phase 6/M5 exit criteria met," "UI-M1 gate criteria met") are not satisfiable with the following items still open — these are not "cleanup," they are blocking work.

**Work:**

1. **M5 executor (ADR-024) — resolve implementation vs. proposal gap**
   - *Current state (2026-09-26 audit, DECISIONS.md:881–938):* ADR-024 is still **Proposed**. A partial runtime-side core exists in `interp/src/lib.rs` but contradicts the ADR's migration contract.
   - *Spawn-refusal-past-worker-cap:* **Implemented and reachable** — `interp/src/lib.rs:1129–1144` refuses spawns loudly past `executor_worker_count()` (default `available_parallelism` capped at 64, `NOCT_WORKERS` override). This is a new observable loud failure **not listed in ADR-024's explicitly-breaking list** (DECISIONS.md:913–916) — the migration contract claims source/value compatibility but the cap refusal breaks it.
   - *Required:* ~~Either (a) add the spawn-refusal to the explicitly-breaking list and amend the migration contract, or (b) revert the cap~~ — **DECIDED (a), 2026-09-26.** The owner kept the cap; ADR-024's explicitly-breaking list now has item (e) for the spawn refusal, and the "Contradicts this ADR today" item (1) is marked resolved. No code change.
   - *TicklessTimerHeap:* **Deferred to Wave 2 by owner decision (2026-09-26)** — complete implementation in `interp/src/lib.rs` but no users, no tests, nothing schedules into it (DECISIONS.md "Implementation status"). The owner was asked to "surface or delete" and chose defer, which converts this from unowned debt into a **Wave 2 entry blocker**: Wave 2 may not start until the heap is surfaced (with the readiness thread) or deleted.
   - *VM/native lowering:* **Not started** — `run-vm` and Cranelift refuse executor-dependent builtins loudly (`unknown-runtime-symbol`); ADR-024 AC4 requires differential suspend/resume/phi coverage before native lowering begins.
   - *Owner action required:* ~~Reconcile `PHASE5_PRODUCTION.md §6` and `CONCURRENCY.md §4` with what actually runs~~ — **DONE (2026-09-26).** Both now carry an explicit *shipped vs. Wave-2* split: the worker cap, bounded bridge, gauges, and reachable cancellation are recorded as observable runtime behavior, and the work-stealing pool, readiness thread, timer heap, and all VM/native task support are recorded as NOT shipped. ADR-024's "Implementation status" was amended to match rather than silently rewritten.

2. **`task_cancel_builtin` — confirm reachability from `.nv`**
   - *Current state:* **Reachable.** `task_cancel_builtin` exists as a real builtin: typeck signature `(Int) -> Unit` at `compiler/src/typeck/mod.rs:113`, lowered to `Instr::TaskCancel` at `compiler/src/nir/lowering.rs:533`, implemented in interpreter at `interp/src/lib.rs:2381–2389`, wrapped as `task::task_cancel` in `stdlib/concurrency/task.nv:55–56`. Tests in `tests/task_cancel.rs` exercise the full pipeline.
   - *Gap:* ~~Document whether timer cancellation is in scope for Phase 6.5 or deferred.~~ **DECIDED: deferred, not Phase 6.5 scope (2026-09-26).** `TicklessTimerHeap` is left unreachable on purpose, and its unreachability is documented on the type itself so it reads as deliberate rather than accidental. Surfacing it honestly requires the readiness thread that *acts on* a popped id — ADR-024's "Timers" bullet, still Proposed, and ADR-024's own open-items section forbids an implementer silently picking it. The one available shortcut, routing the M4 blocking `sleep_builtin` through the heap, was rejected: it breaks the at-least timing contract the deadline-based poll deliberately provides (the regression the audit fixed) and adds process-global mutable timer state, i.e. the ambient authority ADR-020/021 forbid. A `timer_schedule`-shaped builtin whose returned ids nothing consumes would be exactly the silent no-op the invariants ban. This is Wave-2 executor work.
   - *Residual parity gap (now explicit, not a blocker for this item):* cancellation is interpreter-only. `noct run-vm` / `noct build` refuse any program containing a `task` declaration, and Cranelift rejects `Instr::TaskCancel` with a loud `UnsupportedInstr` naming the instruction — so every backend refuses identically (exit 1), but the cancellation *semantics* are exercised on the interpreter path only. Closing that needs a task registry in `runtime-native` plus the VM spawn path, and lowering only the flag-write would produce a native build that reports a cancellation that cannot happen.

3. **Managed mode / ARC runtime — name the blocker explicitly**
   - *Current state:* **Zero runtime integration.** ARC runtime exists as `interp/src/arc.rs` (HeapRegistry, ArcValue, WeakValue, UnownedValue, ManagedError) with unit tests — but it is **not wired into any backend**. The interpreter has `arc` module imported but no managed-mode execution path; NIR has `Mode::Managed` and managed instructions (`heap_alloc`, `arc_retain`, `arc_release`, `weak_new`, `weak_upgrade`, `unowned_new`) but lowering for them is stubbed; Cranelift backend explicitly marks managed-mode as Step 4/out of scope (`compiler/src/backends/cranelift/lower.rs:8`, `driver.rs:12`).
   - *UI-M1 impact:* UI-S0 (ARC runtime prototype) cannot validate ARC viability without a managed-mode execution path. This **blocks UI-M1 gate criterion (a)** (UI_SPEC.md:106: "ARC behavior is viable under real workloads") and therefore blocks Phase 7's UI-M1 precondition.
   - *Required:* Explicitly name "managed-mode execution path (interpreter + VM + native)" as a Phase 6.5 blocker. Do not carry forward silently.
   - *Verified 2026-09-26 (gate run, not a report):* **still blocked, and
     the gap is now measured rather than assumed.** A managed-mode
     program cannot call any ARC operation:
     - `interp/src/lib.rs` has `eval_builtin` arms for all seven
       (`heap_alloc_builtin`, `arc_retain_builtin`, `arc_release_builtin`,
       `weak_create_builtin`, `weak_load_builtin`, `unowned_create_builtin`,
       `unowned_load_builtin`) and `interp/src/arc.rs` has the runtime —
       but **none of the seven is in `is_builtin`** (`interp/src/lib.rs:1354`),
       and **`compiler/src/typeck/mod.rs` has zero references to them**. So
       a program naming one gets `E0201 unknown identifier`, the arms are
       unreachable, and the only builtins that work are the ones threaded
       through all layers. That is precisely the interp-only violation the
       mirror rule forbids, so the work is not "complete" in any usable
       sense.
     - Real: the `managed` keyword (lexer `token.rs:54` + `mod.rs:981`, parser
       `grammar.rs:311-400`, HIR mode tag) and the NIR variants
       (`instr.rs:78-84`: `HeapAlloc`, `ArcRetain`, `WeakLoad`, …).
   - **Amendment 2026-12-02 (supersedes the next four bullets, kept as history).** Commit `20856ce` (2026-09-28) landed the managed-mode mirror, package-root import resolution, ARC ownership and an identity-diff path; `5991051` fixed VM `.length`. As of this snapshot `libs/ui` uses ARC, has `tests/` and `docs/overview.md`, and `examples/ui_demo` runs end to end (`noct run lib/main.nv`, exit 0). The bullets through "will not build" describe the older 2026-09-26 state; the measured verdicts immediately below are current. Do not read the historical bullets as current.
- *UI-S1 does not use ARC at all:* `libs/ui/lib/*.nv` contains **zero**
     ARC/managed calls — its only two hits for `managed`/ARC are comments.
     `cycle_mitigation.nv` is honest pure-value code whose own header says
     the checks "are checks on values and a heap object needs different ones"
     once real ARC lands. `register_child`, `validate_widget_tree`, and
     `make_unowned_parent` (named as delivered) do not exist; only
     `diff_widgets`/`diff_widgets_depth` do. `libs/ui` also has no `tests/`,
     no `README.md`, and no `docs/overview.md` — although `cycle_mitigation.nv:47`
     points readers at that last file.
   - *The demo does not run:* `noct run lib/main.nv` in `examples/ui_demo`
     fails `E0101 cannot resolve imported module 'ui'`, cascading to ~20
     unknown-identifier errors. `compiler/src/modules.rs` never reads
     `nestpkg.nvpm`, so a manifest `path:` dependency cannot resolve; the
     resolver only searches sibling dirs, `vendor/`, and store roots.
     (`examples/reference-crud` works only because it declares no
     dependencies.)
   - *Consequence for the gate:* criteria (a) real-workload ARC,
     (b) weak/unowned noise, and (c) re-render performance are all
     **unevaluable** — not failing, not passing. Nothing has been measured.
     Criterion (d) (dogfooding) is likewise unassessable while the demo
     will not build.
   - *Measured 2026-09-26, UI-M1 gate criteria (a)-(c):*
     - **(a) REAL WORKLOAD: PASS.** `libs/ui/lib/ownership.nv` puts the
       widget tree on the managed heap (see below) and
       `libs/ui/tests/ownership_test.nv` exercises it: root with no
       parent, child→unowned→parent traversal resolving to the parent's
       tag, `Weak` observing a live parent (`Some`), and the same `Weak`
       yielding `None` once the only strong reference is released (which
       proves the release actually freed the object). All five pass on
       the interpreter. ARC is no longer a prototype — it is the
       ownership model of a real package.
     - **The shape that works is a flat arena, and that is a finding, not
       a shortcut.** The managed heap is write-once from `.nv`: you can
       allocate a value and read it back, but you cannot store into an
       object you already hold. So a parent created complete can never
       afterwards gain a strong `kids` list, and a nested `parent ->
       children` owning tree cannot be built after the fact. What builds
       honestly is the direction that needs no mutation: every child is
       allocated with an `unowned` back-reference to a parent that
       already exists, while the application holds every node strongly.
       No strong cycle is possible by construction, which is exactly what
       makes the `unowned` back-reference sound.
     - **(b) NON-OWNING RATIO: PASS, at half the bar.** The gate's bar
       (owner-set) is at most 2 non-owning references per node. The
       steady state uses exactly 1 per child (its parent back-ref) and 0
       per root; a `Weak` appears only as a transient observer, never as
       structure. `ownership_test.nv` proves each child's single
       back-ref resolves, so the count is measured, not asserted.
     - **(c) RE-RENDER PERFORMANCE: FAIL.** A 100-node
       `column(text, ...)` re-render (`diff_widgets`, identical trees,
       nothing to find) costs **1,907 ms**; at 250 nodes it costs
       **7,665 ms**; a 1,000-node build+diff measured **227 s** wall.
       Build is quadratic (`list_append_builtin` copies the list per
       element) and the diff is superlinear (the `Mutation` chain is
       rebuilt by copying through `graft`/`push`/`reverse`). The value
       model copies everywhere, so no interactive budget — 16 ms, 100
       ms, even 1 s — is reachable at any reasonable scale with this
       implementation. An `Arc`-identity diff (comparing heap ids instead
       of deep values) would change the asymptotics, but that is a
       redesign of `cycle_mitigation`, not a tuning pass. Recorded as a
       fail with data rather than a smaller certified size, because a
       smaller number would certify a UI framework that cannot render a
       UI.
     - *Corroborating inventory (code-reading, exact locations):* the
       interpreter copies on (nearly) every operation, so the
       superlinear curve is structural, not a hot spot:
       `interp/src/lib.rs:1077-1078` clones the whole `Function`
       (including its `Vec<TypedStmt>` body) on every call;
       `:1095` clones the entire global scope per call;
       `:1097` clones each argument twice (evaluate, then bind);
       `:2925` (`Ident`) clones on every variable read, so reading a
       1,000-element list copies it;
       `:3111` (`Index`) clones the whole list then walks to `nth(i)`,
       so a loop over children is O(n^2);
       `:2389` (`list_append_builtin`) clones-then-pushes, so building a
       list is O(n^2);
       `:2573` (`arc_load_builtin`) deep-clones the heap value under the
       lock, so every widget load copies;
       `cycle_mitigation.nv:158-205` rebuild the mutation chain node by
       node, and `diff_slot` passes both child lists by value per slot
       (1,000 slots x 1,000-element copies) plus a function-body and
       scope clone per call.
       The identity diff (`diff_live_pair`) makes the identical-tree
       case O(1) but still walks every child slot through this same call
       path when one leaf changes, so it cannot reach sub-millisecond
       either — that limitation is measured (N1), not assumed.
       Path to sub-ms, in order (estimates, not measurements): O(1)
       cloning via `Rc`/persistent vectors (also fixes append) and
       `Rc<str>`/interned strings; resolve names at lowering time
       (frame slots, not string-hashed scopes); move the diff into
       native code over an arena (`runtime-native` already exists);
       fold a CONTENT hash (not structural version) into each node so
       equal hashes skip subtrees; dirty-path updates so a change costs
       O(depth). The first three should take minutes to seconds; the
       last three are what make sub-millisecond realistic.
      - *Amendment 2026-12-02 — gate (c) verdict changed to **PASS** at the
        re-render budget.* The O(N^2) term was not the value diff but the
        position-by-position walk: `xs[i]` copies the whole list in the
        interpreter on every access. A new interpreter-only builtin,
        `arc_identity_diff_builtin([Arc<T>], [Arc<T>]) -> [Int]`, scans
        both lists in one pass and returns only the positions whose heap
        ids differ; `diff_live_kids` now visits those positions alone.
        Measured with `libs/ui/tests/rerender_test.nv` after the change:
        **N0 identical 0 ms / 0 mutations; N1 one-changed-leaf at 1,000
        nodes 13 ms / 1 mutation** (previous run in the same environment:
        729–1,526 ms). Budget: ≤16 ms. The remaining cost is proportional
        to changed positions, not tree size, so the identical-frame case
        stays O(1) and a one-leaf change is O(changed). Not sub-ms yet,
        and a frame whose *every* leaf changes still pays O(N) loads —
        the deeper Rc/interning and content-hash work above is deferred,
        not claimed. VM/native refuse the new builtin loudly, matching
        the existing managed-UI precedent.

4. **Standard Error trait — decide, or document every distinct shape**
   - *Current state:* **Not decided.** `stdlib/error/traits.nv:5–10` explicitly reserves trait-based error handling for M4+ (requires trait/impl support, SPEC.md C4). `ERROR_HANDLING.md:62–66` confirms: "`E` in `Result<T, E>` is an ordinary Noctivue type… standard-library error trait/convention is Deferred."
   - *Distinct error shapes introduced so far (each module invents its own):*
     - `Result<T, String>` — foundation convention (E3), used by `db/sqlite.nv`, `net/http/*.nv`, `concurrency/task.nv`, `fs/*.nv`, `process/command.nv`, `result/result.nv`, `error/ffi.nv`, `error/macros.nv`
     - `ErrorInfo { code: String, message: String, source: String }` — structured record in `stdlib/error/types.nv:12–16` with free functions `error_info`, `error_info_display`, `error_info_context`
     - `enum ErrorCode { BadRequest, Unauthorized, Forbidden, NotFound, Conflict, RateLimited, Internal }` — in `examples/noctivue-expert-server-service.nv:55–63`
     - `struct AppError { message: String }` — in `examples/nightshade/lib/core/errors/exceptions.nv:1–5`
     - `Result<T, String>` with pinned string literals for pool (`"pool max_size must be at least 1"`, `"pool exhausted (max_size reached)"`) — `stdlib/db/pool.nv:36,57`
   - *Required:* Explicit go/no-go on a standard `Error` trait for M5. If deferred again, document the convention (e.g., "all stdlib fallible fns return `Result<T, String>`; structured records use `ErrorInfo`; application enums are free") and add a linter rule to flag new ad-hoc shapes.

5. **Panic/unwind semantics for native mode — decide**
   - *Current state:* **Deferred.** `ERROR_HANDLING.md:44–46`: "A panic in **native mode** aborts the current process (or, where the platform/runtime configuration allows, unwinds to a defined boundary — exact unwind-vs-abort configurability is **Deferred**)." `NIR.md:92,190,200,203`: `panic`/`assert`/`to_int` builtins not representable in NIR yet; `CondBranch` truthiness vs interpreter strict-Bool panic divergence confined to ill-typed programs.
   - *Phase 6 impact:* Real I/O shipped (Postgres-class driver authorized per ADR-024 hybrid revision DECISIONS.md:720–726, TLS via rustls+ring authorized same entry) — but panic/unwind contract for native FFI boundaries is undecided.
   - *Required:* Decide unwind-vs-abort for native mode before Phase 7's multi-target work (WASM, C++ interop) makes it load-bearing. Record as ADR amendment.

6. **Imports/exports — settle as decided, not proposed**
   - *Whole-module import (`import event + event::kind_closed()`):* **Already legal** per MODULES.md §2 (item import `import path::Item` works). The fix is a style-guide + linter rule ("prefer whole-module import over 3+ per-item imports from one module"), not new grammar.
   - *Re-exports (`export import ...`):* **Proposed** in MODULES.md §5 — must be implemented. Implement `export import resilience::prelude::*` (or `export import resilience::prelude`) so consumers see one import, not nine, without weakening per-declaration `export` as the visibility default. Do NOT make whole-file export the default.
   - *Diagnostic gaps in MODULES.md §4.1 (must fix before/during re-exports, since re-exports increase surface area):*
     - **Gap 1:** `pkg::Type` qualifier not stripped — unaliased module names (`import semver::version` registers `version`, never `semver`) leave qualifier in place, causing type mismatch pointing at type not missing import (MODULES.md:95–102). Fix: register full module path as alias or strip unaliased qualifiers in rewriter.
     - **Gap 2:** Private-access errors blame the alias — `p.private_one()` (where `private_one` lacks `export`) emits `E0201 unknown identifier p` instead of naming the private item and the `export` fix (MODULES.md:104–109). Flat use gets `W0101` hint; qualified form does not. Fix: qualified private access should emit the same hint or a dedicated diagnostic.
   - *Update MODULES.md:* Mark all of the above as **Decided**, not "Proposed."

**Exit criteria:**
- ADR-024 status changed from **Proposed** to **Accepted** (or explicitly rejected with migration path), with spawn-refusal contradiction resolved and `TicklessTimerHeap` fate decided.
- `PHASE5_PRODUCTION.md §6` and `CONCURRENCY.md §4` reconciled with shipped behavior (no "M5 design" language for what runs today).
- Managed-mode execution path has a concrete plan with owner and timeline, or is explicitly deferred with UI-M1 impact acknowledged in writing (not silent).
- Standard Error trait: go/no-go recorded as ADR; if deferred, convention documented and linter rule added for ad-hoc shapes.
- Panic/unwind semantics for native mode: go/no-go recorded as ADR amendment.
- Re-export syntax (`export import ...`) implemented and working; whole-module import style rule in linter (default-on or default-off per style-preference convention).
- Both diagnostic gaps in MODULES.md §4.1 fixed (unaliased `pkg::Type` stripped; qualified private access emits actionable hint).
- MODULES.md updated: §1 directory-module nesting rules, §5 re-exports, and §4.1 diagnostic gaps all marked **Decided**.

**Go/No-Go for Phase 7 (M6):**
- **Phase 6/M5 exit criteria met?** **NO.** The content-store criterion was met (2026-09-26); hosted deployment, metrics/traces, and signed audit gates passed in run `46965351622`. The independent second-team onboarding criterion remains open.
- **UI-M1 gate criteria met? (amended 2026-12-05)** **YES, for the bounded prototype.** (a) ARC ownership/lifetime behavior is exercised by `libs/ui/tests/ownership_test.nv`; (b) the actual widget graph is immutable and needs zero non-owning widget links, while the separate arena test proves its `Unowned` link does not retain a parent; (c) the identity-preserving 1,000-node one-leaf diff measured 5 ms in an optimized local run against a ≤16 ms budget and still reports exactly one mutation; (d) `examples/ui_demo` now dogfoods a 57-node operations dashboard through imports, layout primitives, state cells, and a frame update. This is a gate to continue rendering work, not a claim of production readiness; component syntax, dynamic collections, and a platform renderer remain absent.
- **FFI-wrapped toolkit fallback genuinely in place?** **NO.** No native-mode FFI-wrapped UI toolkit exists; ADR-001 fallback is architectural intent, not implemented code.
- **Conclusion (amended 2026-12-02):** **Historical NO-GO.** At that snapshot the M5 onboarding gate and UI-M1 evidence were incomplete; subsequent amendments below supersede this verdict.
- **Amendment 2026-12-03:** The M5 onboarding blocker is closed for this
  project by the owner-approved, isolated AI-assisted surrogate described
  in §8. It is explicitly not represented as a human second-team review.
  The M5 prerequisite is therefore met under that accepted substitution;
  UI-M1's separate fallback condition remains unchanged.
- **Amendment 2026-12-05:** UI-M1 is met for the bounded immutable widget
  prototype, so the FFI-wrapped-toolkit fallback is not required for this
  initial rendering slice. The browser demo exercises scalar WASM exports
  through JavaScript DOM glue; it is not a WASM build of `libs/ui`. M5
  remains met under the owner-approved surrogate, with no human second-team
  review claimed.

## 10. Phase 7 — M6: Multi-Target Compilation & Interop Expansion

**Preconditions:** Phase 6.5 exit criteria met (which subsumes Phase 6/M5 exit criteria for the backend-app side); UI-M1 gate criteria (UI_SPEC.md §4) met or the FFI-wrapped-toolkit fallback in use for the UI side — this phase's WASM/mobile work assumes *a* UI story exists, not necessarily the in-house one.

**Work:**
1. **Backend-neutral code-generation contract and planner (complete)** —
   established the NIR-to-artifact interface, adapted Cranelift, added an
   initial LLVM adapter, and made `noct build` default to capability-aware
   automatic selection. Keep the planner synchronized with backend support
   as backend capabilities evolve.
2. **Complete native Cranelift lowering** — finish control-flow and
   aggregate lowering, and differential-test the resulting native
   programs against the interpreter/VM.
3. **Load-bearing borrow checking** — enforce ownership and use-after-
   move rules on native code paths, with focused diagnostics and tests.
4. **Finish native FFI** — complete the declared native ABI surface and
   validate calls in both directions across the runtime boundary.
5. **Reproducibility gates in CI (already covered)** — the CI workflow
   tests package-lock behavior, stdlib parsing, fresh-checkout fixtures,
   differential execution, and project scaffolds; hosted CI run
   `46989211784` passed.
6. **LLVM backend** — an initial adapter emits scalar/control-flow LLVM IR
   and native objects through Clang. Hosted CI run `46989211784` passed the
   Clang-backed LLVM CLI build/run and object/link tests on Linux. Named
   struct construction, field reads, and immutable field updates now lower
   through LLVM; tuple/list construction, indexing, and length are also
   lowered. A CLI test compares aggregate output against the interpreter,
   VM, and Cranelift, then adds LLVM when Clang is available; validation of
   this expanded LLVM path passes locally with Clang 23.1.7 on Windows/MSVC,
   including object emission, final linking, and execution. This does not
   establish arbitrary cross-target support. LLVM now lowers enum tags and
   payloads, `Option`/`Result` constructors and extraction, `??`, and
   `EarlyReturn` (`?` propagation); a Clang-backed fixture now matches
   interpreter, VM, and Cranelift output for these cases. Broader
   runtime/FFI coverage and wider backend parity remain.
7. **WASM backend and web UI** — the `wasm32` NIR backend emits numeric and
   control-flow modules, with executable Node tests compared against the
   interpreter and NIR VM. It now defines a bounded host-import ABI, exported
   linear memory and heap base, UTF-8 string descriptors, and slot-based
   structs, tuples, lists, and enum/`Option`/`Result` values. See `WASM.md`
   for layouts, imports, and explicit limitations. This is not WASI, a
   stabilized cross-runtime ABI, or a browser renderer. Node parity tests
   cover scalar conversions, UTF-8 output, representative aggregates, host
   function imports, and allocator-driven memory growth against the
   interpreter and NIR VM. The browser dashboard smoke test consumes scalar
   exports through JavaScript DOM glue; it does not compile `libs/ui`.
8. **REPL & script mode — complete.** Persistent declarations and bindings
   use the existing interpreter, with failed-turn rollback and tests;
   `noct run file.nv` remains script execution without project scaffolding or
   a `main` ceremony.
9. **Freestanding native profile — v1 complete.** It emits a bare-metal ELF
   object for `x86_64-unknown-none`, with an explicit scalar/control-flow NIR
   subset, no Noctivue runtime imports, and errors for unsupported
   runtime-dependent features. Broader target support, runtime services, and
   executable linking remain out of scope for this slice.
10. **Gated C++ interop shim tier** — the JSON binding approach in FFI.md
    §9 is implemented as `noct cxx-shim`. The generated C-ABI wrapper and
    matching Noctivue declarations keep C++ objects opaque and translate
    exceptions. The end-to-end fixture is implemented; the sanitizer/hosted
    CI gate remains open. No arbitrary header parsing, templates, multiple
    inheritance, or by-value C++ objects in v1.
11. **Workspace/multi-package support — complete.** Workspace resolution
    and a shared lockfile support packages in one repository; see
    `TOOLCHAIN.md` for current workspace behavior and limits.

**Exit criteria:**
- The backend facade preserves Cranelift's existing native output and
  exposes target, optimization, artifact-format, and error information.
- Control flow, aggregates, borrow checking, and native FFI are covered
  by focused native tests; supported native behavior agrees with the
  Phase 1/2 interpreter/VM oracle.
- CI verifies lockfile stability, stdlib parsing, and fresh-clone
  behavior.
- Supported native fixtures compile and run through Cranelift and LLVM;
  supported numeric/control-flow, string, and representative aggregate
  fixtures compile to WASM and execute in a WASM runtime, with differential
  testing against both the interpreter and NIR VM.
- A browser smoke test executes scalar WASM exports and checks the dashboard
  DOM adapter; a Noctivue widget renderer is not an M6 WASM exit criterion.
- `noct repl` supports interactive evaluation with the same semantics
  as `noct run`, including persistent declarations; script mode remains
  available without project scaffolding.
- The FFI.md §9 exit criterion (C++ shim round-trip under a sanitizer in
  hosted CI) remains open until the CI evidence is recorded.
- A multi-package workspace builds, tests, and locks dependencies
  consistently across its member packages via `noct`.

**M6 scope boundary (2026-12-05):** M6 closure covers the implemented,
locally tested backend and interop subsets above, subject to the pending
post-`ebcde9f` hosted CI gate. Aggregate-by-value C ABI signatures and
cross-target final linking are explicitly deferred and are not closure
criteria. The WASM host ABI remains provisional rather than a stabilized
cross-runtime contract; compiling `libs/ui` to WASM and WIT/component
integration (`Tier::WasmComponent`) are later work, not M6 deliverables.

**Status log (2026-12-02, amended 2026-12-03):** M6 implementation is
underway by user direction. The hosted M5 deployment evidence passed, and
the onboarding gate is now closed under the owner-authorized AI surrogate
recorded in §8; human sign-off is not claimed. Work item 1 is complete:
a shared NIR backend contract now wraps Cranelift and `noct build` routes
through the capability-aware planner. Hosted CI run `46989211784` passed
workspace CI, reproducibility gates, and Clang-backed LLVM object/link
tests; the hosted M5 deployment run `46989211994` also passed. `noct repl`
is implemented on the M0 interpreter (`noct-cli/src/cmd_repl.rs`, CLI tests in
`noct-cli/tests/repl.rs`), and `noct run file.nv` already supplies script
mode. The REPL keeps declarations and local bindings across prompts,
recompiles retained declaration source for context without re-executing prior
entry bodies, and rolls back session bindings/declarations after failed
execution. LLVM is selectable manually and by
the new automatic planner; it currently covers scalar arithmetic, calls,
strings/printing, and CFG/phi lowering; Clang object emission and the CLI
build/run path now pass hosted CI. Named struct construction, field reads,
immutable field updates, and tuple/list construction/indexing/length now
have LLVM lowering, with end-to-end output compared against the interpreter
and VM, and against Cranelift for its accepted subset; Clang 23.1.7 on
Windows/MSVC passes the Clang-gated object, link, and execution path. LLVM
now lowers enum tags/payloads, `Option`/`Result` constructors and extraction,
`??`, and `EarlyReturn` for `?` propagation, verified across interpreter,
VM, Cranelift, and LLVM for the tested subset. Aggregate-by-value C ABI
signatures and cross-target final linking are explicitly deferred from M6;
no broader LLVM parity is claimed. The
planner uses Cranelift for
development by default and prefers LLVM for production or performance
intents only when the module and toolchain are compatible.
Cranelift control-flow/aggregate lowering, load-bearing borrow checking,
source-level C FFI (including a C `strlen` round-trip), and reproducibility
CI are recorded complete. Broader ABI coverage remains part of backend
parity. M5's onboarding gate is closed under the owner-authorized AI
surrogate in §8; human sign-off is not claimed. The freestanding v1 object
profile is implemented and covered by CLI tests for loop/call emission,
absence of Noctivue runtime imports, and rejection of hosted I/O; it does not
provide an executable link/startup path or support targets beyond
`x86_64-unknown-none`. The C++ shim now has an approved JSON contract,
`noct cxx-shim` generator, and a C++/Noctivue round-trip fixture; its
AddressSanitizer execution and hosted CI result remain to be verified.
At this 2026-12-03 snapshot, WASM/web, broader freestanding services/targets,
C++ sanitizer-gate completion, and multi-package workspaces remained
outstanding; the status is superseded by the 2026-12-05 amendment below.

**Fixed-width ABI update:** commits `5315545` and `26ee090` add and complete
`Int8`/`Int16`/`Int32`, `UInt8`/`UInt16`/`UInt32`, and `Float32` across
typechecking, the interpreter, NIR VM, Cranelift, LLVM, aggregates, and the
host C ABI. Hosted CI run `47037469305` passed the workspace suite,
packaging/reproducibility checks, grammar check, and UI checks. The subsequent
target-aware ABI slice derives LLVM `repr(C)` field layout and allocation size
from the target data layout and uses target-width pointer signatures; i686 and
64-bit layout/object coverage is recorded in the M6 tracking. This does not
establish general 32-bit runtime support or cross-target final linking.

**M6 implementation update (2026-12-05):** `m6-repl-persistence`, scoped
workspace support, and the freestanding v1 object profile are complete and
are no longer open M6 items. The WASM backend now emits a host-import ABI,
linear memory and heap base, static UTF-8 strings, string operations, and
slot-based aggregate values. Its Node parity fixture compares supported
output with both the interpreter and NIR VM. This backend slice remains in
progress: the host ABI is not yet a stabilized cross-runtime contract, the
browser demo still uses scalar exports and JavaScript DOM glue, and WASM does
not yet compile `libs/ui`. The C++ shim implementation and round-trip fixture
are present, but its sanitizer/hosted-CI gate remains open as documented in
`FFI.md` §9. Hosted workflow `47008383783` passed the `EarlyReturn` slice;
this closes that specific CI question. Local WASM smoke, build/parity, and LLVM
smoke/build suites pass, and the ignored Playwright browser smoke test passes
locally. The Windows C++ shim round-trip test passes without ASan enabled. The
latest hosted CI result (`47506362537`, on `ebcde9f`) predates the current
M6 additions. Hosted run `47547149995` on `58db45d` passed the WASM compiler
smoke tests but failed the Linux C++ shim ASan test at final linking because
`-lstdc++` was ordered before the C++ objects. The follow-up fixes that
link-order issue; a new hosted run is required. Since `cargo test --workspace`
failed, the later WASM build/parity and Playwright workflow steps did not run
in that hosted attempt; their local suites pass.

## 11. Phase 8 — M7: Cross-Ecosystem Package Interop

**Preconditions:** Phase 7/M6 exit criteria met — the WASM backend and
C++ shim tier both need to exist before this phase can build on them.

**Work, by tier (ADR-015):**
1. **Native (`.nv`)** — already the baseline from M4 onward; this phase
   only adds the manifest trust-tier field itself (TOOLCHAIN.md §3) so
   every dependency, regardless of tier, declares which one it's in.
2. **C-shim** — extend `noct add` to fetch and build plain C libraries
   and any Rust crate that exports a `cdylib`/`extern "C"` surface
   (whether hand-written or `cbindgen`-generated); no new trust
   handling needed, this reuses FFI.md §1–8 as-is.
3. **C++-shim** — wire `noct add` to the FFI.md §9 shim generator for
   packages that opt into it; Experimental status propagates into
   `noct audit` output so it's visibly distinct from tier 1/2
   dependencies, not silently equivalent.
4. **WASM-component** — resolve and link WIT-typed WASM components as
   dependencies through the M6 WASM backend; no embedded foreign
   runtime, so this tier's trust handling matches tiers 1–2 once the
   component's interface is verified against its WIT signature.
5. **Foreign-runtime bridge** — embed a JVM/CPython/JS runtime behind a
   marshaling boundary for ecosystems with no C-shaped or
   WASM-component export. Per dependency, this requires: (a) an
   explicit opt-in in the manifest (never a transitive default), (b) a
   declared error/nullability translation (foreign exceptions/
   `undefined` mapped to `Result`/`Option` at the boundary, not left
   as an unhandled foreign failure mode), and (c) `noct audit` flagging
   it as outside the default signing/audit trust tier, with its
   packaging-size and startup-cost impact surfaced, not hidden.
6. **Documentation of the non-goal** — record explicitly (STYLE_GUIDE.md
   or this plan) that no tier performs automatic source-to-source
   translation of foreign packages into `.nv`; tiers 2–4 call
   already-compiled/typed artifacts, tier 5 calls a foreign runtime.
   This keeps M7's actual guarantee distinct from the stronger,
   unsupported "everything becomes `.nv`" claim.

**Exit criteria:**
- One real dependency is successfully pulled in through each of tiers
  2–5 into the M4 reference app (or a comparable demo), each visibly
  labeled by tier in `noct audit`/`noct doc` output.
- The foreign-runtime bridge's error/nullability translation is
  exercised by a test that triggers a foreign-side failure and confirms
  it surfaces as a normal `Result::Err`, not an unhandled foreign
  exception crossing into Noctivue code.
- A dependency audit report distinguishes tier 1–4 (default trust) from
  tier 5 (flagged, opt-in) dependencies for a project mixing all five,
  so the M5 audit story (Phase 6) isn't silently weakened by M7.

## 12. Parallel Track — UI (research spike through UI-M1, hardening through UI-M2)

Runs alongside Phases 1–7, does not gate Phases 1–4 (UI_SPEC.md §4).
Earliest reasonable start for UI-S0: end of Phase 1 / during Phase 2,
once there's a stable enough language to build a managed-mode prototype
against.

```text
UI-S0  ARC runtime prototype        — can start once Phase 1 lands
UI-S1  Widget-tree prototype        — after UI-S0 validates ARC viability
UI-M1  Promotion to production      — only if all UI_SPEC.md §4 gate
                                       criteria pass
UI-M2  Enterprise/production UI     — accessibility, theming/design
                                       tokens, app-scale state management,
                                       per-platform packaging
                                       (desktop/mobile/web); targeted
                                       during the Phase 5/6/6.5 window
```

UI-M2 can proceed independently on accessibility, design tokens/themes,
state/API design, and native desktop/mobile renderer prototypes. A WASM
renderer for `libs/ui` is a separate integration gate: the current UI uses
managed `Arc<Widget>` values, while WASM lacks managed-mode support and a
stabilized host/runtime contract. M7's WASM-component tier is also not
implemented: `Tier::WasmComponent` metadata is not a WIT binding or component
linker.

If UI-S0/UI-S1 fail their gates on that timeline, Phases 5–7 (and thus
"build a full-stack app") do **not** block indefinitely on it: the
fallback is native-mode Noctivue with a UI layer built by FFI-wrapping
an existing native UI toolkit, per the "one language, two modes" design
(ADR-001). UI-M1/UI-M2 stay the preferred path; the fallback exists so
enterprise-app delivery has a floor that doesn't depend on the widget-
tree research succeeding on schedule.

## 13. What "Start Building a Real Project" Means at Each Phase

| After phase | What you can actually build |
|---|---|
| 1 (M0) | Non-UI scripts/programs run via `noct run`; good for validating language ergonomics, not for shipping anything |
| 2 (M1) | Same, faster iteration via VM; async programs once lowering lands |
| 3 (M2) | Native binaries — CLI tools, servers, systems-ish code become realistic |
| 4 (M3) | Real multi-file projects with dependencies, tests, and formatting — the first point where "start a project with Noctivue" means something close to what it means in an established language |
| 5 (M4) | **Standard apps**: networked, data-backed services — REST APIs against a real database, with logging and config — the "build a to-do app with a real backend" tier |
| 6 (M5) | **Enterprise-grade apps**: the M4 app hardened with observability, security auditing, resilience patterns, and a deployment/CI pipeline a company can actually run in production |
| 6.5 (Foundation Reconciliation) | **Foundation settled** (executor contract, ARC runtime path, module system, re-exports); Phase 7 remains gated on M5 exit criteria — see the amended Go/No-Go in §9 |
| UI-M1 (if reached) | UI applications (single-app/prototype maturity) |
| UI-M2 (targeted alongside M5) | Production/enterprise UI — accessible, themeable, packaged per platform, usable as the front end of the M5-tier backend for genuine full-stack delivery |
| 10 (M6) | **One-language coverage**: the same source targets native (Cranelift/LLVM), WASM/web, script/REPL use, embedded (freestanding profile), and can call into existing C++ libraries — the "C++/Python/Rust/Flutter/Java/JS, one language" claim becomes checkable rather than aspirational |
| 11 (M7) | **Ecosystem breadth**: real PyPI/npm/Maven/crates.io libraries usable as dependencies at an explicitly labeled trust tier per package, closing the gap between "the language is capable" and "the language has libraries" |

## 14. Amendment Note

Like DECISIONS.md, changes to this plan's phase ordering are amendments,
not silent rewrites — if a phase's exit criteria turn out to be wrong or
a dependency was missed, record why here rather than quietly
reordering.
