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
prototype still lacks component syntax, dynamic collections, and a
platform renderer, so this gate permits further implementation rather
than a production UI release.

If UI-S0/UI-S1 fail their gates, this document's Confirmed status on
ADR-005 (the *model*) is not automatically invalidated, but the
*implementation path* would require a new ADR amendment (DECISIONS.md
§2, amendment process).

## 5. Rendering Targets — Initial Browser Smoke Test

The UI-M1 gate is now met for the bounded prototype. A browser smoke demo
uses the numeric WASM exports with a small JavaScript DOM adapter. It does
not compile `libs/ui` to WASM or define a general host ABI. Desktop/mobile
renderers, managed-WASM support, and production rendering commitments
remain deferred.
