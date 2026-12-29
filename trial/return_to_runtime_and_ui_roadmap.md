# Resume the Runtime and UI Engine Roadmap

Purpose: restore the project context that preceded the language-style
exploration. The language work is a deliberate detour to improve how Noctivue
and its UI are authored; it does not replace the original runtime/UI goals.

## Original goal and chosen order

The initial task was to close the requirements in `trial/findings1.md`, then
choose between the custom native runtime ABI and the UI engine. The user later
made the intended order explicit: **build the native runtime first, then
continue the UI engine**.

Use these reports as the roadmap sources:

* `trial/findings1.md` — original gap inventory, status notes, and follow-up
  priorities. It is dated 2026-12-15; verify each reported status against
  current code and tests rather than assuming every item is still open.
* `trial/RUNTIME_NATIVE_IN_NOCTIVUE.md` — detailed native-runtime feasibility,
  architecture, build/link strategy, and phased plan. Its recommendation is
  to prove a small runtime-free bootstrap executable first, then build the
  shared systems-language/compiler foundations. It explicitly recommends
  keeping ABI v1 stable during migration.
* `trial/RUNTIME_ABI.md` — current hosted runtime ABI description and
  contract. It is an implementation contract, not yet a promise of permanent
  ABI stability.
* `trial/UI_ENGINE_PLAN.md`, `trial/native_ui_engine_design.md`, and
  `trial/native_ui_engine_implementation_backlog.md` — accepted engine
  architecture, constraints, and implementation sequence.

## Current direction to preserve

### Native runtime

The immediate runtime milestone is the report's Phase 0 bootstrap spike:
prove a runtime-free Noctivue build can produce a small native executable
without Cargo/Rust/CRT dependencies or hidden compiler-runtime imports. Do
not begin by porting every runtime export or the GUI backend. Keep the hosted
ABI v1 working while the runtime-free compilation and direct link path are
proven. The report's later phases cover systems-language foundations, core
runtime exports, direct build/link tooling, platform adapters, and hardening.

Before continuing, review current work in `runtime-native-nv/` and
`trial/Noctivue Native Runtime/`, plus the present `findings1.md` status, so
existing runtime work is continued rather than duplicated.

### UI engine

The accepted strategy is to preserve the current UI engine as the default and
build the new engine as an isolated opt-in path selected by `--ui-engine new`.
`--web` remains the platform target; unsupported new-engine targets must fail
explicitly, never silently fall back. Native targets use native controls and
Skia composition, not a bundled WebView.

Composition feasibility work has passed its recorded GTK4/Xvfb CI gate and a
Win32 child-surface spike. Those are limited feasibility proofs, not
production adapters or complete GPU/display/accessibility validation. The
backlog remains the authority for platform exit criteria.

At the time this reminder was written, the task tracker still had active work
for the parallel-engine rollout, CLI platform shorthands, Skia GPU surfaces,
and device screen-reader validation. It also had pending benchmark, typed ABI,
state reconciliation, layout/semantics, Win32/GTK4 production adapter, web,
Android/iOS, and release-gate work. Recheck the tracker before choosing the
next item. **Do not access the user's phone for validation**; device checks
remain opt-in and the user previously requested no further phone access.

## What happened before the detour

The project had progressed through native/runtime and UI feasibility research,
selected the native-first UI strategy, and was implementing the engine
backlog. The user then raised the broader problem that Noctivue UI code felt
messy and asked for a stronger language identity. That led to the rejected UI
authoring draft, language-style surveys, and the current colon-led
equations/pipeline/route proposal demonstrated by `trial/lane_pulse.nv`.

The current language implementation plan is
`trial/noctivue_language_change_implementation_plan.md`. It requires completing
the core grammar, formatter/LSP, VS Code, and website gates before migrating
existing `.nv` sources. Once that language work is complete, return to the
original gap/runtime/UI roadmap rather than beginning another open-ended
syntax survey.

## Worktree safety

The repository had extensive unrelated, uncommitted runtime, compiler, CLI,
UI, and example changes when this reminder was created. Preserve them.
Inspect `git status` and each relevant diff before resuming; do not reset,
revert, or broadly format the worktree. When committing planning files, stage
only the named documents.

## Resume checklist

1. Finish and validate the agreed language plan and its editor/documentation
   gates; defer broad `.nv` migration until those gates pass.
2. Re-read `trial/findings1.md` and the native-runtime report, confirming
   completed gaps against the current tree.
3. Continue the runtime-first Phase 0 bootstrap milestone while preserving
   the hosted ABI v1 path.
4. Continue the active UI engine backlog in its accepted order and retain the
   legacy engine as default until the release criteria are met.
5. Revisit `findings1.md` follow-ups only after the runtime and UI milestones
   have their agreed exit evidence.
