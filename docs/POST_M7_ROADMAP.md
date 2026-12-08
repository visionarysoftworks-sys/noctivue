# Post-M7 Language and Framework Roadmap

**Status:** Owner-directed pre-M8 scope; feature implementation begins after
M7 exit criteria are closed. Bounded evidence gathering and draft planning may
proceed during M7 under the preparation lane below. Detailed specifications,
target matrices, sequencing dependencies, and acceptance tests remain to be
planned.

## Purpose

M7 is the first broad foundation: a usable language and toolchain with
multi-target support, tiered package interoperability, and production UI
targets. It is not the end of Noctivue's development. This roadmap describes
how to make that foundation more correct, coherent, reliable, and useful
before taking on the Noctide IDE milestone.

The goal is to become a compelling alternative for chosen workloads through
measured strengths and clear trade-offs—not to claim blanket superiority over
Rust, C++, Python, Java, JavaScript, or other established languages.

The pre-M8 destination includes complete language-level backend parity,
coverage for the declared embedded target matrix, a general macro system,
source-to-source transpilation, and comprehensive C++/WIT interoperability.
These are commitments in scope, not claims about current implementation.

## Competitive capability agenda

Noctivue should learn from the strengths that make Rust, Python, C, C++, and
Go valuable, then solve for them as one coherent Noctivue experience. This is
not a mandate to copy their syntax or accumulate a checklist of features.
The competitive target is to reduce the cost of moving from idea to reliable,
shipped software across a product's backends and platforms.

| What developers value in | Noctivue's version of that strength | Evidence required before M8 |
|---|---|---|
| **Rust** — memory safety, native control, and abstractions that can avoid runtime cost | Make ownership/borrowing and managed ARC fit one legible language and diagnostics model; preserve predictable native behavior without forcing every project into the same memory strategy. | Safety and ownership regression suites across backends; code-generation and runtime benchmarks against equivalent Rust workloads; measured onboarding friction. |
| **Python** — low ceremony, fast experiments, and access to a broad library world | Keep one-file run and REPL workflows immediate while retaining static checking for maintained programs; grow useful batteries and make foreign libraries reachable through explicit, inspectable boundaries. | Time-to-first-run and REPL usability studies; package and interop tasks from real projects; honest startup/runtime and ecosystem comparisons. |
| **C** — direct hardware access, small runtime assumptions, stable ABI, and portability | Provide explicit layouts and FFI plus a genuinely usable freestanding profile across the declared embedded target matrix, with no hidden managed-runtime requirement. | ABI/layout conformance, size and resource measurements, and build/run or object-consumption evidence for every declared embedded target. |
| **C++** — low-level capability, abstraction, and a vast body of existing software | Offer expressive generics and general macros under a coherent safety/tooling model, with comprehensive C++ and WIT interoperability and tested source-transpilation paths for declared inputs. | Cross-backend abstraction tests and benchmarks; published C++/WIT compatibility matrices; independently maintained interop fixtures; behavioral checks for each supported transpilation subset. |
| **Go** — approachable code, straightforward concurrency, fast builds, and a cohesive toolchain | Make structured concurrency, cancellation, errors, builds, tests, packages, and deployment work through one consistent official workflow without hiding failure or resource limits. | Cross-backend task/concurrency tests, reproducible build and startup benchmarks, clean offline package workflows, and end-to-end project deployment exercises. |

These are comparative objectives, not claims that Noctivue already matches
those languages or will dominate every individual category. Noctivue should
aim to outmatch them on the combined workflow: a team can move between
native/backend code, embedded targets, services, and application UI without
changing project model or surrendering clear semantics at the boundaries.
On a workload where a specialist language remains materially better, the
toolchain and documentation should say so.

Before calling the pre-M8 destination achieved, establish representative
workloads and reproducible baselines for compile time, iteration time,
runtime/latency, memory and binary size, target coverage, package friction,
and correctness. Set success thresholds from those baselines before
optimizing. Publish methodology, competing-tool versions, results, and
trade-offs; do not infer competitive advantage from isolated microbenchmarks
or feature counts.

## Rules for sequencing

1. Close M7 against its actual exit criteria before beginning post-M7 feature
   implementation. Local fixtures, implementation presence, or a passing
   subset do not substitute for hosted, independent-upstream, or platform
   evidence. During M7, only the bounded preparation work below may run ahead.
2. Record a reproducible problem and its user impact before choosing
   implementation details. Keep unsupported cases explicit and fail closed
   until their semantics are designed.
3. Use the interpreter and existing differential tests as behavioral
   references where applicable. A backend must either preserve the language
   contract or reject unsupported input clearly; it must not silently diverge.
4. Require an ADR or spec amendment for changes to confirmed semantics,
   package trust, memory ownership, or compatibility. Preserve migration and
   versioning rules as they are established.
5. Each stage has an exit gate. Reorder only with recorded evidence and an
   explicit amendment; do not start dependent feature work early.

## M7-overlap preparation lane — start now, finish in the post-M7 stages

This lane allows M7 to build useful evidence and specifications for later
stages without expanding M7 or pre-empting its exit gate. Preparation is
limited to inventories, reproducible examples, requirement matrices, and
draft proposals. It does not authorize post-M7 feature implementation or
claims of support. If preparation finds an M7 defect, route it through M7;
otherwise carry the evidence into the corresponding stage below.

| Post-M7 stage | Safe work during M7 | Finish and gate |
|---|---|---|
| **1 — Correctness** | Start an evidence-backed list of documented failures, high-risk boundaries, known test gaps, and minimal reproducers. Separate confirmed defects from hypotheses; do not broaden M7 to fix unrelated items. | Validate and prioritize the inventory in Stage 1; critical/high issues need a tested fix or accepted mitigation. |
| **2 — Backend parity** | Map current language features to each backend's documented support, executable tests, and explicit rejections. Record discrepancies between lowerers, capability checks, and docs. | Resolve the contract and close behavioral gaps in Stage 2; no parity claim from the inventory alone. |
| **3 — Runtime and embedded** | Collect candidate embedded architectures, toolchain availability, runtime assumptions, and resource constraints. Treat candidates as research, not a supported-target promise. | Approve the target/runtime matrix and validate every entry in Stage 3. |
| **4 — Macros and transpilation** | Gather likely use cases and draft decision lists for hygiene, phase ordering, diagnostics, provenance, resource limits, and source-language subsets. Do not lock syntax or semantics without the required spec/ADR. | Approve specifications before implementation in Stage 4. |
| **5 — C++ and WIT** | Inventory ABI, ownership, exception, lifetime, async, and WIT feature gaps against the M7 boundary and existing fixtures. Keep M7's scalar-only WIT and experimental C++ claims unchanged. | Publish and test the compatibility matrices in Stage 5. |
| **6 — Toolchain and v1** | Select representative workloads and draft reproducible measurement procedures for compile/iteration time, runtime, memory, binary size, package friction, and UI rendering. Record tool versions and environmental controls. | Establish and publish comparable baselines in Stage 6 before setting optimization thresholds or making performance claims. |

M7 acceptance work remains the priority. Preparation artifacts must not
change M7 acceptance criteria, add unsupported behavior, or delay required
hosted and platform evidence. Complete each inventory or proposal in its
own post-M7 stage; Stage 0 remains the mandatory implementation gate.

## Stage 0 — M7 closure and a trustworthy baseline

**Precondition:** complete `IMPLEMENTATION_PLAN.md` §11, including hosted
platform gates, independent upstream evidence, mixed-tier and offline/failure
acceptance, and all UI-M2 targets.

Before moving on:

- Publish a concise, evidence-linked status for every M7 exit criterion.
- Distinguish local fixture evidence from hosted and independently maintained
  upstream evidence.
- Verify clean-store, frozen/offline, tamper, failure-path, and audit/doc
  behavior against the same lock.
- Record known limitations that remain intentionally unsupported.
- Reconcile status claims in `ROADMAP.md`, `IMPLEMENTATION_PLAN.md`,
  `PROGRESS_SURVEY.md`, and subsystem specifications.

**Exit:** the M7 acceptance suite passes in its required hosted matrix, and
the docs accurately describe what shipped and what remains unsupported.

## Stage 1 — Framework problem inventory and correctness

Create a maintained issue inventory from compiler/runtime failures, test
gaps, user-reported friction, and documented limitations. For each item,
record a minimal reproducer, affected configurations, expected behavior,
severity, owning subsystem, and regression test. Prioritize semantic
miscompilations, crashes, data loss, lock/cache corruption, and misleading
success before ergonomics or new features.

Initial evidence-backed investigation areas:

- **Compiler and diagnostic consistency:** verify parser, resolver, type
  checker, formatter, and LSP agree on supported syntax and report useful,
  source-located errors. The current docs already record documentation/status
  drift as a recurring risk.
- **Backend contract:** preserve the capability-first backend planner and
  test supported programs behaviorally. Document every rejection at the
  boundary rather than implying universal parity.
- **Package/build reliability:** test deterministic resolution, integrity,
  cache invalidation, atomic artifact placement, and failure recovery across
  standalone and workspace projects.
- **Runtime contract:** ensure ownership, errors, traps, cancellation, and
  resource cleanup behave consistently wherever a backend claims support.
- **User-facing framework:** validate real UI behavior, lifecycle, and
  accessibility on each supported target; data contracts or scalar WASM
  smoke tests alone are not renderer evidence.

Seed inventory for the preparation lane (documented limitations, not defect
findings): `BACKEND_STRATEGY.md` records backend parity gaps and explicit
rejections; `CONCURRENCY.md` records the orphaned timer heap and interpreter-
only cancellation/task behavior; `TOOLCHAIN.md` and `UI_SPEC.md` record the
planned fine-grained build graph, `noct dev`, and production renderers. Stage 1
must revalidate each status, affected configuration, user impact, and test
coverage before assigning severity or calling anything a defect.

**Exit:** all critical/high-severity issues found in the baseline are fixed or
have an accepted, documented mitigation; each fix has a regression test; no
known high-impact correctness issue is hidden by a broad feature claim.

## Stage 2 — Complete language-level backend parity

Make the language contract a single source of truth across every maintained
execution backend. The pre-M8 goal is complete parity for the language-level
semantics, not a best-effort subset. Platform-specific APIs still require
platform-specific contracts; they must not be mistaken for differences in
core language behavior. Align every backend's support query with its lowerer
and diagnostics.

The existing gaps in `BACKEND_STRATEGY.md` are part of this work: Cranelift's
unsupported `Switch`, explicit stack memory operations, closures, and managed
ARC; LLVM's narrower parity boundary; aggregate-by-value C ABI and
cross-target final linking; and the provisional core-WASM ABI. Resolve the
semantics first, then implement and test the common language contract across
the backends.

For each selected capability:

- Define semantics and ABI/layout rules before implementing a lowerer.
- Add a focused interpreter/VM/native/WASM comparison where those modes
  apply; test emitted and executed artifacts, not just generated text.
- Exercise both accepted and rejected inputs, with the backend planner's
  decision tested against the actual lowerer.
- Keep target/toolchain limitations distinct from language limitations.

**Exit:** every language-level feature has matching, executable conformance
coverage across all maintained backends. Platform APIs and ABI extensions
have a published support matrix; mismatches are diagnosed rather than
silently accepted.

## Stage 3 — Runtime, memory, concurrency, and embedded coverage

Resolve cross-backend runtime gaps deliberately. `CONCURRENCY.md` identifies
interpreter-only task behavior, VM/native refusal, an orphaned timer heap, and
unshipped Wave 2 executor pieces. `MEMORY_MODEL.md` and the backend strategy
also describe areas where managed/native behavior is not yet unified.

Define and implement a coherent runtime, memory, and concurrency contract
across the backends. Complete the embedded target matrix as part of this
stage: name the supported embedded architectures, targets, and runtime
profiles, then provide a tested compiler/toolchain path for every entry.
Do not surface a timer, synchronization primitive, ownership operation, or
runtime service that a supported execution path cannot actually use.

**Exit:** published runtime and concurrency claims match tested behavior;
resource limits, cancellation, joins, ownership failures, and error
propagation have defined behavior for each backend. Every target in the
declared embedded matrix passes its build and execution/object acceptance
gates.

## Stage 4 — General macros and source-to-source transpilation

Design and implement a general-purpose macro and compile-time
metaprogramming system, followed by source-to-source transpilation for
explicitly supported input languages and feature sets. Use M7 applications
and the growing library corpus to choose the first useful cases, but do not
silently narrow the stated pre-M8 deliverables.

Specify expansion hygiene, phase ordering, diagnostics, determinism,
resource limits, and interaction with the type system before implementing
macros. Specify source-language coverage, semantic mismatches, provenance,
generated-code debugging, and unsupported-feature behavior before
transpilation. Changes to confirmed language semantics require a spec/ADR;
both features must work with the formatter, LSP, tests, and build tooling.

**Exit:** general macros and the planned transpilation coverage are specified,
implemented, deterministic, and covered by cross-toolchain and
behavioral-equivalence tests; diagnostics preserve source provenance.

## Stage 5 — Comprehensive C++ and WIT interoperability

Expand the experimental C++ shim and scalar-only WIT-component slice into
comprehensive, interoperable interfaces. "Universal compatibility" is the
goal across the published C++ standards, ABIs, WIT features, runtimes, and
platforms in Noctivue's declared support matrix; it does not mean pretending
that unspecified ABIs or unbounded third-party code have identical behavior.
Keep exception, ownership, resource lifetime, memory, async, and error
mapping rules explicit.

**Exit:** the published compatibility matrices have end-to-end coverage on
every listed target, including independently maintained implementations;
unsupported or mismatched contracts fail clearly.

## Stage 6 — Toolchain, ecosystem, and v1 maturity

Turn the M7 foundation into a dependable way to build and maintain real
projects. Prioritize the documented toolchain gaps: a real registry and
publishing workflow (currently a target rather than a live service),
fine-grained shared build-graph nodes, `noct dev`, and complete audit,
documentation, and lock consistency. Improve supply-chain visibility without
claiming that signatures or trust tiers prove code safe.

Establish reproducible performance and usability baselines for representative
compiler builds, application startup/runtime, package workflows, and UI
rendering. Compare only like-for-like workloads and publish methodology and
trade-offs. Use results to choose optimization and framework work; do not
optimize from isolated anecdotes or claim general language superiority.

Adopt explicit compatibility, release, and deprecation policies before
promising stability. Keep ecosystem growth sustainable: library quality,
ownership, documentation, tests, versioning, and maintenance matter alongside
the raw package count.

**Exit:** new projects can be created, built, tested, documented, audited,
and released reproducibly through the official toolchain; performance and
compatibility claims have repeatable evidence. The language and toolchain v1
has a stable specification, compatibility/deprecation policy, migration
guidance, and verified support matrices.

## Final milestone — M8: Noctide Zenith

M8 remains the final IDE milestone, but **Noctide Zenith development is
deferred until the official Noctivue library ecosystem contains more than
500 libraries**. The threshold means at least 501 distinct, published,
non-deprecated libraries in the official registry; examples, applications,
unpublished packages, and duplicate listings do not count. Verify the count
from registry records when the gate is proposed, and record the evidence.

Both conditions are required to begin M8: the threshold is met and every
pre-M8 stage above has passed its exit gate. Neither condition substitutes
for the other or for M8 acceptance criteria. Preserve the existing Noctide
goals in `NOCTIDE_IDE.md`: the IDE must use the authoritative
compiler/toolchain and ultimately support developing Noctivue itself.

## References

- `ROADMAP.md` — milestone definitions and sequencing.
- `IMPLEMENTATION_PLAN.md` §11 — M7 exit criteria.
- `BACKEND_STRATEGY.md` — backend support and parity boundaries.
- `CONCURRENCY.md` and `MEMORY_MODEL.md` — runtime and ownership contracts.
- `TOOLCHAIN.md` — package, build graph, and development lifecycle.
- `NOCTIDE_IDE.md` — deferred M8 goals and acceptance criteria.
