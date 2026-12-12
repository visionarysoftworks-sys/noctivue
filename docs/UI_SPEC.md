# UI_SPEC.md — UI Architecture

**Status:** Widget-tree model Confirmed (ADR-005); implementation
Experimental, gated by a research spike (§4). UI state model Open.

## 1. Model

Flutter-style declarative widget tree, expressed as ordinary Noctivue
code — not a separate markup or templating language:

```nv
Dashboard:
    column:
        text("Analytics")
        button("Refresh"): refresh()
        graph(data: revenue, type: line)
```

Expanded form of the same tree:

```nv
Dashboard:
    column:
        header:
            title("Analytics")
            button("Refresh"):
                refresh()

        graph:
            data: revenue
            type: line
            height: 320

            x_axis:
                field: date

            y_axis:
                field: amount

            tooltip:
                enabled: true

            legend:
                enabled: true
                position: bottom
```

## 2. "Ordinary Package," Not Compiler Magic

The UI framework (`column`, `button`, `text`, `graph`, etc.) is built
using public compiler/language APIs — the colon-block-as-trailing-
closure desugaring described in DECISIONS.md Issue 2 — rather than
special-cased in the compiler frontend. This keeps Noctivue's promise
that there is one language, not a language-plus-UI-DSL (Principle 1).

Component declarations (`Dashboard:`) are, syntactically, identical to
struct declarations (SYNTAX.md §11); which one a given declaration *is*
resolves during name resolution based on how the declaration is used
(built via calls that assemble a tree vs. built via field literals).
This is flagged as the highest-risk open syntax question in the spec
(DECISIONS.md Issue 2) and must be validated by a working parser/
resolver prototype before it is promoted to Confirmed.

## 3. UI State — Prototype Decision

The `libs/ui` prototype uses immutable, bottom-up widget values: each
parent strongly owns its children, while state cells live outside the
widget graph. Widget nodes carry no parent pointer, `Weak`, or `Unowned`
reference. Constructors create new nodes rather than mutating existing
ones, so ordinary parent/child cycles cannot be formed. The prototype
validates depth and shape at tree boundaries and tests weak/unowned
lifetime behavior separately in its ARC ownership fixture.

This selects candidate #2 (value-oriented state) for the UI prototype.
It is a framework-level construction rule, not a guarantee that arbitrary
managed application graphs are cycle-free. Weak-by-default closure
capture remains rejected. The separate `LiveNode` ownership fixture is
an ARC semantics experiment; it is not the widget tree's storage model.

State declarations in components use the `state` statement shown in the
grammar (SYNTAX.md §10, `state_decl`):

```nv
Dashboard:
    state loading = false
    state revenue = []
```

Component `state` syntax remains open and is not implemented. The current
prototype uses explicit `Cell` values and frame APIs; further state
semantics need a separate design decision.

## 4. UI Research Track

Managed/UI development proceeds **in parallel** with native-language
development, but as a research spike, not a committed production
feature, until concrete gate criteria are met.

| Stage | Goal |
|---|---|
| **UI-S0** | ARC runtime prototype: validate that ARC (with `weak`/`unowned`) is workable as managed mode's core mechanism at all. |
| **UI-S1** | Widget-tree prototype: build and dogfood the immutable, value-state model selected in §3, and test its ownership/cycle behavior. |
| **UI-M1** | Promotion of the bounded prototype after evidence for ARC viability, cycle mitigation, render performance, and dashboard dogfooding. **Gate passed 2026-12-05 for continued UI/rendering work, not as a production-readiness claim.** |

Evidence: the executable operations-dashboard dogfood builds a 57-node
tree and exercises a state-cell frame update; the 1,000-node identity
diff finds one mutation in 5 ms in an optimized local run (≤16 ms budget);
ownership tests show a child `Unowned` back-reference does not retain its
parent, while the actual widget graph needs no non-owning links. The
prototype still lacks component syntax and dynamic collections. The first
Windows-native UI-M2 renderer slice is now implemented, but this gate permits
further work rather than a production UI release.

If UI-S0/UI-S1 fail their gates, this document's Confirmed status on
ADR-005 (the *model*) is not automatically invalidated, but the
*implementation path* would require a new ADR amendment (DECISIONS.md
§2, amendment process).

## 5. Rendering Targets — Initial Browser Smoke Test

The UI-M1 gate is now met for the bounded prototype. A browser smoke demo
uses the numeric WASM exports with a small JavaScript DOM adapter. It does
not compile `libs/ui` to WASM or define a general host ABI. A first
Windows-native renderer slice now exists; browser and Android adapters,
managed-WASM support, and production release packaging remain under the
owner-directed M7 UI-M2 scope below.

## 6. UI-M2 Renderer and Build Targets

The M7 delivery target is one ordinary Noctivue UI application that can be
developed and released for Windows desktop, browser, and Android. UI-M2 is
the full gate on those targets: accessible controls, design tokens/themes,
app-scale state/API behavior, real pixel rendering, and platform release
packaging. It is not satisfied by the scalar WASM browser smoke test.

The GUI standard-library foundation in §7 is a prerequisite deliverable,
separate from the UI-M2 platform adapters. It defines the reusable layout,
input, state, frame, controls, resource, and error contracts that the
remaining Windows, browser, and Android UI-M2 work must consume. Complete
and verify that library before proceeding with those remaining adapters.

Rendering remains behind platform adapters, not compiler special cases.
The first adapter is a Noctivue-owned Windows-native renderer. Browser and
Android adapters follow against the same UI-facing API. Browser rendering
must use an explicit managed-UI host/serialization boundary; the current
core-WASM backend does not make `Arc<Widget>` directly portable. Android
requires its own device/emulator launch and release-bundle path. Research and
record the native drawing APIs and browser host boundary before implementing
those renderer slices; release formats are specified below.

All three adapters use the shared build graph and artifact prefix defined in
TOOLCHAIN.md §2.5. Development mode watches source, manifest, and resource
inputs, rebuilds affected graph nodes, then restarts the Windows/Android app
or refreshes the browser. The initial workflow does not promise live-state
hot reload. `noct build --release` produces a platform bundle; development
intermediates and final bundles remain isolated by profile, target, backend,
product, and package. The GUI standard-library prerequisite is defined in
`IMPLEMENTATION_PLAN.md` §11; after it passes, the separate U0–U4 UI-M2
platform sequence delivers Windows, browser, and Android adapters through
clean-checkout acceptance.

The UI-M2 gate uses a dedicated example app, not an expansion of
`examples/ui_demo`. Native targets must expose platform semantics,
keyboard/focus, and screen-reader behavior; the browser target must meet
WCAG 2.2 AA. The first Windows release artifact is a portable directory/ZIP.
Android acceptance produces an APK for CI/sideloading and an AAB for
distribution. U0 records the platform boundary before renderer work. The
initial Windows slice now opens a Win32 window, draws retained rectangles and
text through GDI, routes native button and close events, and uses standard
push buttons with keyboard focus and platform accessibility providers. Local
acceptance confirms rendered GDI pixels and a button-driven redraw; screen
reader behavior and portable release packaging remain open. Custom pixels
alone do not expose accessible controls. This vertical slice is evidence for
the native boundary only; it does not yet provide the dirty-subtree pipeline,
cached layout/text/draw lists, general hit-testing, full control set, or
resource ownership guarantees in the standard-library foundation in §7.
Interactive widgets should map to standard Win32 controls, whose providers
expose them to UI Automation; custom controls need their own providers.
Browser output uses semantic HTML controls as the
accessible source of truth; Canvas may be used for decorative/custom pixels
but not as the only representation of meaningful controls. Android may use
native Views/Canvas for custom drawing, but custom controls must implement
accessibility nodes, events, keyboard, and directional input; prefer standard
platform controls where they fit. These are adapter constraints, not a shared
drawing API.

Platform references: [Win32 messages and queues](https://learn.microsoft.com/en-us/windows/win32/winmsg/about-messages-and-message-queues),
[Windows GDI](https://learn.microsoft.com/en-us/windows/win32/gdi/windows-gdi),
[UI Automation provider overview](https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-providersoverview),
[Android custom-view accessibility](https://developer.android.com/guide/topics/ui/accessibility/views/custom-views),
[Android custom drawing](https://developer.android.com/develop/ui/views/layout/custom-views/custom-drawing),
[MDN Canvas accessibility concerns](https://developer.mozilla.org/en-US/docs/Web/API/Canvas_API#accessibility_concerns),
and [MDN ARIA guidance](https://developer.mozilla.org/en-US/docs/Web/Accessibility/ARIA).

## 7. GUI Standard Library Foundation (UI-M2 Prerequisite)

These are shared GUI standard-library deliverables, not the cross-platform
UI-M2 adapter plan. The remaining UI-M2 work depends on this stable,
tested API. The library's per-frame pipeline contract is:

1. Poll and normalize OS/window input (pointer, keyboard, IME, resize).
2. Batch and route events using current z-order and hit-test bounds.
3. Apply state transitions and mark only affected subtrees
   `LayoutDirty`, `StyleDirty`, `PaintDirty`, or `TextDirty`.
4. Recompute constraints, DPI-scaled geometry, and clipping only where layout
   is dirty.
5. Reuse shaped text/glyph caches and static subtree draw commands; batch
   output by pipeline, clip, and texture.
6. Present only when dirty or when an active animation requires a frame.
7. Propagate backend/callback failures and release owned resources explicitly.

Logical coordinates are the UI-facing source of truth; adapters convert to
physical pixels using the current DPI scale. Layout defines min/max/grow/shrink
constraints, clipping, and stable z-order, and hit-testing follows the same
resolved geometry and ordering as painting. Cache invalidation must be
observable and testable; a full-tree rebuild is not the default response to
every state change. Headless checks and the Windows/MSVC gate establish the
stdlib foundation. Browser and Android renderer implementation and their
release gates remain subsequent UI-M2 work.

The low-level frame/event API remains available, while the standard entry
point owns window creation, event polling, dirty redraw, and teardown. The
common hello-world path must be concise without making errors, callback
outcomes, or resource ownership implicit. Core controls separate interaction
and focus behavior from visual slots/tokens so users can restyle or custom
paint without rewriting input semantics.

The following is an **illustrative target API**, not currently runnable
Noctivue syntax. It captures the desired zero-boilerplate use and explicit
callback failure behavior; the concrete surface syntax is a later API gate:

```nv
fn delete_task() -> Result<(), String>:
    // application action

main():
    ui.run("Tasks", 640, 480):
        button("Delete task"):
            ui.confirm_modal(
                title: "Delete this task?",
                body: "This action cannot be undone.",
                confirm: "Delete",
                cancel: "Keep task",
                on_confirm: delete_task,
            )
```

The modal owns explicit open/close state and reports confirm, cancel, Escape,
and callback failure as outcomes. It participates in normal layout,
hit-testing, focus traversal, and accessibility; it is not a special drawing
path. Window, font, image, texture, and native-handle lifetimes follow
documented ownership rules and tear down on both success and error paths.

The standard-library catalog is not proof of implementation completeness.
Each advertised interactive widget must be backed by the active adapter for
layout, hit-testing, input, rendering, accessibility, and explicit failures.
Platform-neutral models must be labeled separately from renderer-supported
behavior. Passing this prerequisite establishes the reusable library
contract; it does not itself close the UI-M2 Windows/browser/Android gates.
