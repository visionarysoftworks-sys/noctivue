# ROADMAP.md — Milestones & Comparative Notes

**Status:** Milestone sequencing confirmed; implementation is in progress.
Dates and effort estimates are intentionally omitted.

## 1. Core Milestones

## 1. Core Milestones

### M0 — Core Language + Interpreter ✅ COMPLETE
- Lexer, parser, AST
- Basic type checker (local inference, function signatures fully annotated)
- Tree-walking interpreter
- Functions (fn, bare decls classified as functions, closures `|params| expr`)
- Structs (`struct Name: field: Type`, struct literals `Name { field: val }`)
- Enums (`enum Name: Variant(payload)`, exhaustive `match`)
- Traits (`trait`, `impl Trait for Type` with verification)
- Generics (`<T>` on functions/structs/enums/traits, monomorphisation not yet)
- Modules (`mod`, `use`, `pub` keywords, `ModDecl` parsing)
- `Result`, `Option`, basic collections (`[T]` lists with `.length`, `.filter`, `.map`, `.sort`)
- Basic I/O (`print`, `println` builtins)
- Spread syntax (`...expr` in struct literals and expressions)
- Struct update syntax (`Struct { ...base, field: val }`)
- Const declarations at top level
- `noct run`, `noct test` (fixture runner with golden JSON)
- Machine-readable diagnostics (`noct diagnostics --json`), `noct ast --json`
- Syntax highlighting generator (`noctivue-syntax/syntaxes/noctivue.tmLanguage.json` from compiler tokens)

**Explicitly excluded from M0:** UI, package registry, native
compilation, LLVM, Cranelift, async, ARC, full managed runtime, macros,
advanced sandboxing, monomorphisation of generics, REPL. This is a deliberately
small MVP surface — see design brief §35; do not silently grow it.

### M1 — NIR + Bytecode VM
Introduces NIR (NIR.md) and a bytecode VM as a faster-iterating
intermediate step before native codegen. This is also where async
lowering (CONCURRENCY.md §7) and the colon-block disambiguation
algorithm (COMPILER_ARCHITECTURE.md §4) get adversarial-test validation.

### M2 — Native Compilation via Cranelift
Native code generation lands (ADR-003). LLVM remains a later,
optional, optimized-build backend, not required for M2.

### M3 — Standard Library + Package Manager + Testing + Formatter + LSP
The production toolchain surface: `stdlib`, `noct` package manager
(manifest format finalized here — TOOLCHAIN.md §3), `noct test`,
`noct fmt`, and the LSP (STYLE_GUIDE.md §6.4 editor integrations begin
here).

**M0–M3 is the core-language MVP, not the whole plan.** It proves the
language works and is usable for non-networked, non-UI programs. It is
deliberately *not* where "build a standard or enterprise-grade app"
becomes true — that's M4/M5 below, plus UI reaching production status.
Do not read M3 as the finish line.

### M4 — Networked & Data-Backed Applications ("standard app" tier)
Everything a normal server-side or client-backend application needs
that a bare language + stdlib collections doesn't provide: production
async I/O, an HTTP client/server, TLS, JSON (de)serialization, database
connectivity with connection pooling, structured logging, and
config/env management. Full detail and exit criteria:
IMPLEMENTATION_PLAN.md Phase 5. This is the tier at which "write a
CRUD API backed by a real database" becomes a fair thing to ask
Noctivue to do.

### M5 — Production & Enterprise Hardening
What separates "an app that works" from "an app a company can run":
observability (metrics, tracing, log correlation), a first cut of
capability-based security and enforced package signing/auditing,
resilience patterns (retries, timeouts, circuit breakers, graceful
shutdown), deployment/packaging conventions, integration/mocking/
property-based testing, CI reference templates, and a formal
SemVer/LTS stability policy for the language and stdlib themselves
(enterprises adopting a language want a stability guarantee, not just
a working compiler). Full detail and exit criteria:
IMPLEMENTATION_PLAN.md Phase 6.

## 2. UI Track (parallel, gated — see UI_SPEC.md §4)

```text
UI-S0  ARC runtime prototype        — can start once Phase 1/M0 lands
UI-S1  Widget-tree prototype        — after UI-S0 validates ARC viability
UI-M1  Promotion of bounded prototype — gate passed 2026-12-05; not a
                                        production-readiness claim
UI-M2  Enterprise/production UI     — accessibility, theming, app-scale
                                       state management, and per-platform
                                       packaging (Windows desktop/browser/
                                       Android); owner-directed M7 exit scope
```

This track runs alongside M0–M3 and does not block them. UI-M1's gate
criteria (UI_SPEC.md §4) are unchanged by this amendment — promotion is
conditional on evidence, not on a calendar. The bounded prototype gate is
now closed; UI-M2 and production renderers remain future work.
What changes: reaching "standard/enterprise-grade full-stack app"
capability is a stated goal of the M4/M5 window, not an open-ended
maybe. The original fallback for UI-S0/UI-S1 schedule risk was an
FFI-wrapped native UI toolkit rather than blocking full-stack delivery on
the in-house widget tree.

**Amendment (2026-12-08):** The earlier M4/M5 target and FFI-toolkit
fallback above are superseded. By owner direction, full UI-M2 is now an M7
exit gate on Windows desktop, browser, and Android. The first renderer is
Noctivue-owned Windows-native; the web and Android adapters follow the shared
build graph and UI API. This expands M7 beyond its prior package-interop-only
scope.

## 3. Explicit Non-Requirements for MVP (M0–M3 only)

Sophisticated capability-based sandboxing (TOOLCHAIN.md §7), a finalized
macro/metaprogramming system, and a self-hosting compiler are all
out of scope for M0–M3, by design (Principle 9 — don't grow the core
prematurely). This is scoped to the core-language MVP specifically:
a first cut of capability sandboxing and enforced package
signing/auditing are picked back up in M5 (§1 above) once there's an
ecosystem worth securing — they are deferred, not abandoned. A general
macro system and self-hosting compiler remain open-ended beyond M5;
M4's serialization story (IMPLEMENTATION_PLAN.md Phase 5) uses a
narrowly-scoped derive mechanism rather than reopening general macros,
and that scoping decision should be recorded as its own ADR when M4
begins.

## 4. Comparative Notes

These comparisons are **lessons to draw from**, not "Noctivue beats X"
claims. They describe design intent, not current implementation or proven
competitive results.

| Language | What Noctivue draws from it | What Noctivue deliberately avoids |
|---|---|---|
| **Rust** | Ownership/borrowing model, memory safety, Cargo's "one tool" ergonomics | Cloning Rust's lifetime *syntax* verbatim; steep learning curve as an unavoidable cost |
| **Swift** | ARC as a viable managed-memory strategy; approachable optional-type ergonomics | — |
| **Dart / Flutter** | Declarative widget-tree UI model | Requiring a second, UI-specific language/DSL layered on top |
| **Python** | Breadth via ecosystem/stdlib rather than core-language bloat; approachability | Fragmented packaging ecosystem (Noctivue mandates one package manager) |
| **Kotlin** | Pragmatic type-system choices, null-safety-by-default philosophy | — |
| **Go** | Simplicity as a first-class value; fast compilation as a goal | Overly minimal generics/error-handling ergonomics |
| **Zig** | Comptime-adjacent thinking around explicitness; no hidden control flow | — |
| **C++** | (cautionary) what unconstrained feature accretion costs long-term | Multiple overlapping ways to do the same low-level thing |
| **TypeScript** | Gradual, inference-friendly static typing ergonomics | — |

`POST_M7_ROADMAP.md` turns these lessons into a measurable pre-M8 capability
agenda: a Noctivue-specific version of the strengths developers value in
Rust, Python, C, C++, and Go, with acceptance evidence rather than a blanket
superiority claim.

## 5. Versioning

This documentation set is **Noctivue Language Specification v0.1**.
Everything in it is experimental. Future changes to Confirmed decisions
are recorded as ADR amendments (DECISIONS.md §2), never silent rewrites.

## 6. Domain & Platform Coverage (ADR-014)

§4's comparative table is aspirational unless the plan actually reaches
each domain those languages own today. This maps domain → what covers
it → where. "Covered" means a milestone exists with exit criteria, not
that it's implemented yet.

| Domain (owned today by) | Noctivue's answer | Where |
|---|---|---|
| Systems/embedded (C++, Rust) | Native mode: ownership/borrowing, zero-cost-ish abstractions, C ABI FFI | M0–M2 (ADR-001), FFI.md §1–8 |
| Freestanding/embedded targets, no managed runtime | Freestanding native profile (no ARC, minimal/no heap assumptions) | M6, Phase 7 below |
| Existing C++ codebase interop | Scoped, gated interop tier distinct from C ABI (no stable C++ ABI to target directly) | M6 shim foundation; M7 package integration, FFI.md §9 |
| Rapid scripting/glue (Python) | `noct run` on a single file already works from M0; M6 adds a real REPL and script-mode ergonomics (no mandatory ceremony for one-off scripts) | M0 (existing), M6 |
| Enterprise backends at scale (Java/Kotlin-adjacent) | Production hardening (M5) + workspace/multi-package project support | M5, M6 |
| UI/mobile (Flutter) | UI-M1 bounded prototype gate passed; full UI-M2 rendering and packaging on Windows desktop, browser, and Android are now M7 exit work | ADR-005, UI-M1/UI-M2, M7 |
| Web (TypeScript/JS) | Bounded core-WASM module and scalar browser smoke exist; actual UI rendering is an M7 UI-M2 gate, distinct from Component Model integration | M6 core WASM; M7 UI-M2 and tier 4 |
| Ecosystem breadth (PyPI/npm/Maven/crates.io) | Tiered package interop: native baseline, C ABI, experimental C++ shim, WIT components, and one explicitly opted-in foreign-runtime bridge in M7 v1; no source transpilation | M7, ADR-015, IMPLEMENTATION_PLAN.md Phase 8 |

### M6 — Multi-Target Compilation & Interop Expansion
**Scoped exit gates closed 2026-12-05.** Hosted CI run `47547611965` on
`d379557` passed workspace tests, Linux C++ ASan, WASM Node parity, and
browser smoke. This records the M6 scope, not full LLVM ABI parity, a
stabilized WASM ABI, a WASM UI renderer, or universal platform support;
see IMPLEMENTATION_PLAN.md Phase 7 and WASM.md.

The original milestone scope was to close the remaining gaps between "Noctivue can build enterprise
backends and UI apps" (M4/M5, UI-M1/UI-M2) and "Noctivue is a credible
one-language alternative to C++/Python/Rust/Java/JS across the domains
those languages own." Concretely: broader WASM parity and host services
(with a path to the same widget-tree UI running in a browser), a scoped C++
interop tier (separate from the Confirmed C-ABI FFI tier, since C++
has no stable ABI to target), a real REPL/script-mode for Python-style
rapid iteration, a freestanding/no-managed-runtime native profile for
embedded targets, and multi-package workspace support for large
codebases. Full detail: IMPLEMENTATION_PLAN.md Phase 7.

### M7 — Cross-Ecosystem Package Interop and UI-M2 Delivery (ADR-015)
**Implementation underway; M7 acceptance remains open.** Provider-owned
integration metadata flows through package resolution and locks, and
explicitly declared provider files are checked and packaged. Local executable
C/C++ package fixtures now pass, and the first Tier 4 slice invokes direct
scalar WIT world functions through a packaged WASM component. Tier 5's
generated bindings and supervised Node 24.23.0 worker are implemented, with
CI gates for the official `semver@7.7.2` integrity and a frozen/offline
mixed-tier fixture. Hosted run `48939955866` passed both the required
mixed-tier gates and the npm-published `semver@7.7.2` integrity/package-call
gate. The required fixture now passes locally on Windows using
the GNU-host Rust toolchain, WinLibs MinGW GCC 16.2, and Node 24.23.0. It
exercises signed registry content and clean-store fetching, and rejects
signature/digest tampering, transitive-only foreign-runtime opt-in, target
artifact mismatch, C++ header mismatch, unsupported WIT imports, lock drift,
malformed bindings, and tampered stored content. A combined real-provider
gate now resolves cJSON and nlohmann-json through a pinned vcpkg registry
baseline, semver through npm, and the WIT component from pinned upstream
source, then builds and invokes them through a signed local Noct index. The
source-pinned test passes locally; vcpkg acquisition and combined hosted
receipts are pending. The durable `examples/m7-interop/` app now runs locally
and has Linux and Windows/MSVC CI gates awaiting their first hosted run. Tier 4 also
tests missing-export and signature-mismatch
rejection and runs a `wasmtime-rb` component fixture pinned to an upstream
commit. M7 still does not transpile packages or cover every ecosystem package.
See `IMPLEMENTATION_PLAN.md` §11 for the authoritative gates and
`PROGRESS_SURVEY.md` for the evidence boundary.

### Beyond M7

M7 is the first broad foundation, not the end of language development.
`POST_M7_ROADMAP.md` defines gated work to improve correctness, framework
coherence, backend/runtime contracts, language usability, and ecosystem
maturity after M7 closes. Its pre-M8 scope includes complete language-level
backend parity, all declared embedded targets, general macros,
source-to-source transpilation, and comprehensive C++/WIT interoperability.
M8 remains the final IDE milestone; it begins only after those stages pass
and the official registry has at least 501 distinct published libraries.
See `NOCTIDE_IDE.md` for its acceptance criteria.

M0–M6 make Noctivue *capable* across systems/backend/UI/web/scripting
domains, but every package in those domains still has to be written in
`.nv` (or be a C/C++ library via FFI). That leaves the actual
day-one advantage of Python/JS/Java untouched: decades of existing
libraries on PyPI/npm/Maven/crates.io. M7 adds a five-tier package
interop system — native `.nv`, C-shim, C++-shim, WASM-component, and
an explicitly lower-trust foreign-runtime bridge tier — rather than one
"import anything" feature, because those tiers do not carry the same
fidelity, performance, or trust guarantees, and conflating them would
overstate what's actually delivered. Full detail:
IMPLEMENTATION_PLAN.md Phase 8, TOOLCHAIN.md §3.
