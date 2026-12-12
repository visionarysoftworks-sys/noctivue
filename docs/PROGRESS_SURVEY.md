# PROGRESS_SURVEY.md — Language Development Progress & What's Next

**Snapshot:** 2026-12-02, `main` at commit `5991051`.
**Evidence:** `cargo build --workspace` (green), `cargo test --workspace`
(583 Rust tests, 0 failures), `noct run lib/main.nv` in `examples/ui_demo`
(exit 0), `noct test` in `libs/ui` (4 passed, 0 failed after this session's
fix), plus the dated audits in `IMPLEMENTATION_PLAN.md`, `DECISIONS.md`,
and `GUI_FIRST.md`.

The snapshot date applies to the historical evidence above. The M7 status
entries below also reflect subsequent local implementation: executable C/C++
package fixtures and the first scalar WIT-component call.

**Update 2026-12-02 (same session):** recommendation steps 1, 2 and 4 are
closed — the docs were reconciled to the code, `libs/ui/tests/ui_test.nv`
now passes 4/4, and `compiler/tests/stdlib_parse.rs` gates every stdlib
file's standalone parse (six files were fixed to make it green). Steps 3
(gate (c) budget) and 5 (committing fixtures) were subsequently closed.

**Amendment 2026-12-03:** The hosted M5 deployment and telemetry gates
remain green. At the owner's request, a separate-context AI agent completed
the public-docs-only onboarding flow in `D:\Projects\Noctivue-M5-Onboarding`:
it ran the copied reference app, added and live-tested `GET /onboarding`,
and validated a fresh CI scaffold through tests, format, lint, interpreter
run, and native build/run. This is recorded as an AI-assisted surrogate,
not a human second-team sign-off. The drill exposed and led to fixes for the
generated CI workflow's invalid Cargo-workspace assumptions and missing
scaffold README commands. The M5 gate is considered closed under this
owner-approved substitute; the lack of human validation remains explicit.

This is a checkpoint taken **before** committing to deep UI work and
third-party library creation. It separates what the code actually does from
what the documentation still claims, and ends with a gated next-step list.

---

## 1. Executive summary

- The **core language is real and stable**: lexer → parser → AST → resolve →
  typeck → HIR → NIR, with three execution paths (interpreter, bytecode VM,
  Cranelift native backend) and a 583-test Rust suite that is green.
- The **toolchain surface is implemented**, not just specified: 18 `noct`
  subcommands are wired, with manifest/lockfile, a global content-addressed
  store, `--frozen`/`--offline`/`--index`, and an LSP with cross-file
  hover/goto.
- The **stdlib is broad** (95 `.nv` files) and the M4 "standard app" data
  surfaces (SQLite, HTTP, JSON, config, structured logging) are present.
- The **managed/ARC path has landed** across typeck, interpreter and VM;
  a `ui` package with ownership and identity-diff tests exists, and the UI
  demo runs end to end.
- **What still blocks a deep UI/library push:** M5's objective gates are
  closed, including the owner-approved AI onboarding surrogate; human
  second-team sign-off was not available. ADR-024 Wave-2 items remain open,
  and the third-party registry is a designated target rather than a live
  service. The UI-M1 bounded-prototype gate closed in this session (5 ms
  for one changed leaf in a 1,000-node optimized run, ≤16 ms budget).

## 2. Milestone status at this snapshot

| Track | Status | Evidence / caveat |
|---|---|---|
| **M0** — Core language + interpreter | ✅ Complete | Compiler crate + 212 unit tests; `noct run`/`test`/`ast`/`diagnostics` wired |
| **M1** — NIR + bytecode VM | ✅ Complete | `noct run-vm`, NIR tests, differential harness |
| **M2** — Native compilation (Cranelift) | ✅ Complete | Control flow and aggregate lowering, native move checks, C `strlen` FFI, and dashboard interpreter/VM/native differential regression |
| **M3** — Stdlib + package manager + fmt + LSP | ✅ Implemented | Manifest `nestpkg.nvpm`, lockfile, content store, 18 CLI commands, LSP protocol tests; a fresh formal "second developer" re-verification is not recorded in this snapshot |
| **M4** — Networked/data-backed apps | ✅ Landed (rescoped) | HTTP client/server, SQLite, JSON, config, log; blocking-thread executor + sync DB per the dated amendments, not the original async/Postgres wording |
| **M5** — Production/enterprise hardening | ✅ Exit gates closed 2026-12-03 (owner-approved AI surrogate) | Hosted Docker deployment/telemetry and signed audit gates passed; clean-context onboarding surrogate created a D: project, changed/live-tested a route, and validated a fresh CI scaffold. No human second-team sign-off is claimed; resilience integration in the reference app remains follow-up work. |
| **Phase 6.5** — Foundation reconciliation | ⚠ Mostly closed, docs stale | Import resolution, re-exports, managed-mode mirror and ARC ownership landed; `IMPLEMENTATION_PLAN.md` §9 still carries the older NO-GO verdict while §13 calls M6 unblocked |
| **M6** — Multi-target + interop | ✅ Scoped exit gates closed 2026-12-05 | Native control-flow/aggregate lowering, borrow checking, source-level C FFI, and capability-aware planning are implemented. LLVM covers the current tested slice: named structs, tuple/list operations, enum tags/payloads, `Option`/`Result`, `??`, and `?` propagation (`EarlyReturn`). Aggregate-by-value C ABI signatures and cross-target final linking are explicitly deferred, not M6 closure gates. The bounded native C ABI v1 includes target-aware layout, scalar/pointer calls, callbacks, fixed-width integers/floats, and explicit rejection of unsupported by-value layouts. REPL persistence, scoped workspace support, and the freestanding v1 object profile are complete. Hosted run `47547611965` on `d379557` passed workspace tests including Linux C++ shim ASan, WASM Node build/parity tests, and Playwright browser smoke. The WASM host ABI remains provisional; the browser dashboard uses scalar exports and JS DOM glue, not `libs/ui`. |
| **M7** — Cross-ecosystem package interop + UI-M2 | 🟡 In progress | Local C/C++ package fixtures execute packaged calls; Tier 4 invokes direct scalar WIT functions, rejects missing exports/signature mismatches, and executes a pinned upstream `wasmtime-rb` component. The hosted npm `semver@7.7.2` gate and required frozen/offline mixed-tier acceptance passed in run `48939955866`. A combined real-provider test now exercises cJSON/nlohmann-json from a pinned vcpkg registry baseline, semver from npm, and the pinned WIT component through a signed local Noct index; local execution passes, while registry-acquisition and combined hosted receipts are pending. The durable `examples/m7-interop/` app covers tiers 1–5 and runs locally on Windows GNU/MinGW; Linux and Windows/MSVC hosted app gates await their first run. All three UI-M2 renderers remain open. The initial package-level shared build graph is implemented for standalone and workspace `noct build`; fine-grained compiler/framework nodes and `noct dev` remain open. |
| **UI-S0** — ARC runtime prototype | ✅ | ARC runtime + managed builtins reachable from `.nv`, interpreter and VM |
| **UI-S1** — Widget-tree prototype | ✅ | Validator, ownership, identity-diff, and re-render suites pass; `examples/ui_demo` dogfoods a 57-node dashboard |
| **UI-M1** — Promotion of bounded prototype | ✅ Gate closed 2026-12-05 | ARC/lifetime evidence, immutable cycle-safe widget graph, 5 ms optimized 1,000-node one-change diff, and executable dashboard dogfood; not a production-readiness claim |
| **UI-M2** — Enterprise UI | 🟡 Planned for M7 | No production rendering target is implemented. M7 requires accessible, themeable, stateful pixel-rendering and release packaging on Windows desktop, browser, and Android; Windows-native rendering is first. Browser rendering needs an explicit managed-UI host boundary rather than assuming `Arc<Widget>` runs directly on core WASM. |

## 3. What is actually in the tree

- **Compiler/interpreter/runtime crates:** `compiler`, `interp`,
  `runtime-native`; NIR with native + managed instruction sets, a bytecode VM
  with host-I/O tests, and Cranelift codegen with an FFI ABI table.
- **Backends:** `noct run` (interpreter), `noct run-vm` (VM), `noct build`
  (native). Differential tests compare all three where supported.
- **CLI (`noct-cli/src/main.rs`):** `run`, `test`, `ast`, `diagnostics`,
  `build`, `create`, `fmt`, `lint`, `add`, `audit`, `publish`, `doc`,
  `vendor`, `get`, `clean`, `outdated`, `completions`, `run-vm`.
- **Module system:** file + directory modules, `export`, `export import`,
  alias rewriting, manifest `path:` roots, `vendor/`, global content store,
  and stdlib-root fallback. 22 dedicated module tests.
- **Stdlib:** 95 `.nv` files across `core`, `collections`, `strings`, `math`,
  `net/http`, `db`, `encoding/json`, `fs`, `env`, `log`, `concurrency`,
  `time`, `testing`, and `gui` (data contracts only).
- **Managed mode:** `heap_alloc`, `arc_retain`, `arc_release`,
  `weak_create`/`weak_load`, `unowned_create`/`unowned_load`, `arc_load`,
  `arc_id` — typed, interpreted, and executed in the VM; Cranelift routes
  them to a loud rejection path.
- **In-tree libraries:** `libs/ui`, `libs/semver`, `libs/terminal` — each
  with `nestpkg.nvpm`, source, docs and `.nv` tests.
- **Examples:** `examples/reference-crud` (working backend app),
  `examples/ui_demo` (working UI tree/diff demo), `examples/nightshade`.
- **Editor support:** `noctivue-lsp` with hover cards, go-to-definition,
  completions, cross-file import-aware roots, and stdio protocol tests.

## 4. Known gaps and risks

1. **UI-M1 gate — closed for the bounded prototype (2026-12-05).** The
   optimized run reports N0 (identical frame) at 0 ms and N1 (one leaf
   changed at 1,000 nodes) at 5 ms with exactly one mutation, under the
   ≤16 ms budget. `stamp_depth` now preserves already-correct immutable
   node identities, so the one-pass `arc_identity_diff_builtin` can prune
   the 999 shared children. A separate tree validator test covers sibling
   UID collisions, malformed shapes/depths, re-parenting, and shared DAG
   nodes. The dashboard dogfood closes the ergonomics criterion for
   continued prototype work; UI-M1 is not a production-readiness claim.
2. **One UI test was stale (fixed 2026-12-02).** `libs/ui/tests/ui_test.nv`
   used `Widget` where `frame`/`status`/`describe_tree` now take
   `Arc<Widget>`; the four call sites were corrected and all four `.nv`
   tests now pass. Kept here as history: it was the concrete blocker for
   dogfooding at snapshot time.
3. **Documentation/code drift (reconciled 2026-12-02; M5 amended
   2026-12-03).** §9's stale "demo does not run" bullets are marked as
   history, and the UI-M1 baseline gates are measured: (a) PASS, (b) PASS,
   (c) PASS, and (d) PASS. The M5 onboarding gate is now accepted under the
   owner-authorized AI surrogate described above; human sign-off is not
   claimed.
4. **Stdlib standalone-parse hygiene (fixed 2026-12-02).** Six files failed
   standalone parse: four with stray leading indentation (`core/add.nv`,
   `core/logic.nv`, `strings/push.nv`, `strings/pop.nv`), plus
   `error/macros.nv` (`if not cond`) and `strings/pop.nv`'s unsupported
   prefix slice. All are fixed and `compiler/tests/stdlib_parse.rs` now
   gates all 95 stdlib files.
5. **Fresh-clone fixture gap (closed 2026-12-02).** The two compiler test
   fixtures (`tests/fixtures/stdlib/probe.nv` and
   `tests/fixtures/stdlib/shadow/probe.nv`) are tracked in commit `f5840a4`,
   so this previously reported fresh-clone gap is closed.
6. **Registry is a target, not a service.** The URL is now recorded in the
   docs, but `noct publish` only validates locally (`--dry-run`); real
   publishing stays refused until signing/integrity are enforced, and there
   is no default registry — `--index <dir>` is the only fetch path today.
7. **M5 exit criteria — closed 2026-12-03 under an owner-approved AI
   onboarding surrogate.** Signing
   is enforced by `noct audit --require-signed [--trusted-keys <file>]`;
   observability (correlation/metrics/tracing) and resilience
   (retry/circuit-breaker/graceful shutdown) stdlib values exist and are
   gated by `tests/m5_test.rs`; ADR-027 (panic/unwind), ADR-028 (SemVer/LTS),
   ADR-029 (error convention) and ADR-030 (signing) are recorded. Still
   open as follow-up: resilience integration in the reference app. The
   hosted Docker pipeline passed against the OTel collector and Prometheus
   (GitHub Actions run `46967413321`). A separate-context AI agent used only
   public docs and `noct` in `D:\Projects\Noctivue-M5-Onboarding`, changed
   and live-tested a route, and validated a generated CI project. This is
   not human sign-off; the owner accepted it as the available substitute.
   The drill fixed the CI template's Cargo workspace assumption and added
   missing scaffold README instructions.
8. **ADR-024 Wave 2 open.** `TicklessTimerHeap` is implemented but
   unreachable (an entry blocker for Wave 2); work-stealing pool, readiness
   thread and VM/native task lowering are not shipped; cancellation is
   interpreter-only.
9. **No native UI rendering backend.** `stdlib/gui/*.nv` are
   backend-neutral data contracts; nothing yet turns `WindowConfig` into an
   OS window or submits `DrawCommand`s to a surface (`GUI_FIRST.md`).
10. **M6 is closed at its scoped gates; M7 is in progress.** Hosted run
    `47547611965` on `d379557` passed Linux C++ shim ASan, WASM Node
    parity/build, and Playwright browser smoke. M6's WASM host ABI remains
    provisional and the browser demo is not a `libs/ui` renderer. M7 now has
    local executable C/C++ package fixtures and a scalar WIT-component call;
    Tier 5 and mixed-tier/offline acceptance pass locally; hosted Ubuntu/
    Clang-ASan and Windows/MSVC gates passed in run `48939955866`. The
    upstream npm `semver@7.7.2` tarball-integrity/package-call gate passed in
    that run. The durable example now runs locally, with its new hosted app
    gates pending. Real-upstream C/C++ coverage and UI-M2 remain open. Tier 4
    has local mismatch and pinned upstream-fixture acceptance, but the fixture
    is not the required published dependency. The owner-directed M7 scope
    includes UI-M2 on Windows, browser, and Android.

## 5. What's next — recommended order before going deep on UI/libraries

These are gates, not a wish list. Do them in order; each one makes the next
cheaper.

1. **Reconcile the docs to the code (done 2026-12-02).** Updated
   `IMPLEMENTATION_PLAN.md` §9's stale demo/gate verdicts and its Go/No-Go,
   and aligned §13. Preserve the amendment convention in
   `DECISIONS.md` — annotate rather than silently rewrite. Output: one
   canonical status page, ideally this survey.
2. **Get `libs/ui` to 4/4 `.nv` tests (done 2026-12-02).** Fixed the
   `ui_test.nv` `Widget` →
   `Arc<Widget>` mismatch. This is small, and dogfooding cannot be evaluated
   while a library test is red.
3. **Close UI-M1 gate (c) with a measured budget (done 2026-12-02).**
   Added `arc_identity_diff_builtin` (typeck + interpreter + `is_builtin`;
   VM/native refuse it loudly), rewrote `diff_live_kids` to visit only
   changed positions, and measured N1 at 1,000 nodes: **13 ms**, inside
   the ≤16 ms budget. `rerender_test.nv` still asserts mutation counts,
   not wall-clock, so the gate is recorded here rather than in a flaky
   timing assertion. Deeper Rc/interning and content-hash work remains
   deferred for all-leaves-changed frames.
4. **Add a "every stdlib file parses standalone" gate (done 2026-12-02).**
   `compiler/tests/stdlib_parse.rs` walks all 95 `.nv` files; six parse
   failures were fixed. The same class of gap caused the missing module
   fixtures — this gate now catches it.
5. **Commit the two missing module fixtures (done 2026-12-02, commit
   `f5840a4`)** so a fresh clone passes `cargo test --workspace`.
6. **M5 gate (closed 2026-12-03 under an owner-approved AI surrogate).**
   Hosted deployment/telemetry and signed audit evidence passed. The
   separate-context public-docs onboarding drill created a D: project,
   changed and live-tested a route, and surfaced/fixed CI scaffold issues.
   No human second-team review is claimed; resilience integration in the
   reference app remains follow-up rather than an exit gate. M6 can proceed
   under the owner's accepted substitution.
7. **Wire the registry, then publish.** Keep `noct publish --dry-run` as the
   only path until signing/integrity pass; define the index/API and the
   publication workflow for `https://github.com/noctivue-language/registry`.
   `stdlib/` stays in-tree foundation; `libs/` are the first candidates for
   third-party publication.
8. **Extend the shared build graph and lifecycle.** The initial package-level
   `noct build` DAG, workspace dependency closure, and output-verified
   incremental cache are implemented while preserving the current
   `.noct/artifacts/<profile>/<target>/<backend>/<product>/<package>/` prefix.
   Add fine-grained compiler/framework stages, atomic output placement, and the
   watch/rebuild/restart lifecycle described in `TOOLCHAIN.md` §2.5.
9. **Deliver UI-M2 Windows-first within M7.** Build the Noctivue-owned
   Windows-native renderer against the shared UI API and graph, then the
   browser host/renderer boundary, then Android. Validate pixel output,
   basic input, accessibility, themes/state, development restart, and
   release packaging on each target. Continue M7's C/C++/WASM-component/
   foreign-runtime package execution work as a distinct but parallel gate.

The post-M7 language and framework sequence is now tracked in
`POST_M7_ROADMAP.md`. Its pre-M8 goals now include complete language-level
backend parity, all declared embedded targets, general macros,
source-to-source transpilation, and comprehensive C++/WIT interoperability.
Noctide Zenith (M8) is deferred until those stages pass and the official
registry contains at least 501 distinct, published, non-deprecated libraries.

## 6. Where the registry fits

- **`stdlib/`** — in-tree foundation, shipped with the compiler.
- **`libs/`** — in-tree libraries under active development; the first
  candidates for publication.
- **Registry (`https://github.com/noctivue-language/registry`)** — where
  third-party, non-stdlib packages will be published. Recorded in
  `README.md`, `docs/TOOLCHAIN.md` §3, and `docs/MODULES.md` §4.
- **Interop packages (M7)** — external PyPI/npm/Maven/crates.io libraries
  integrated at an explicitly declared trust tier; a separate, later
  concern from publishing native `.nv` packages.

## 7. Reproduce this snapshot

```bash
cargo build --workspace
cargo test --workspace                       # 583 passed, 0 failed
cd examples/ui_demo && noct run lib/main.nv  # exit 0
cd ../../libs/ui && noct test                # 4 passed, 0 failed
```
