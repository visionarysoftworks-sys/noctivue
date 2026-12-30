# Noctivue UI DSL Design Draft

Status: approved UI DSL direction, 2026-12-30; implementation baseline.
This document extends, but does not replace, `trial/noctivue_language_spec.md`.
The existing language spec remains authoritative for core syntax and the UI
model transaction contract. The example is illustrative, not compiler-valid
or performance evidence.

## 1. Selected direction

The UI DSL is a typed package layer, not a set of new globally reserved core
keywords. Its declaration roles remain:

| Form | Responsibility |
|---|---|
| `model` | Owned mutable UI state and its mount/dispose lifetime |
| `pulse` | Pure derived data with tracked dependencies |
| `surface` | A typed, declarative component tree |
| `bind` | Attaches a root surface to a window or host |

The UI package manifest registers the syntax provider and the exact forms it
supports. The provider expands only to typed core/UI intermediate nodes. It
must remain deterministic, hygienic, source-traceable, and unable to emit
arbitrary source text or access the filesystem or network.

### User-selected design choices

- Keep the four UI declaration roles; broaden the provider vocabulary instead
  of adding core keywords for every widget or style.
- Keep the approved model transaction semantics: serialize handlers, commit
  model writes atomically, roll back model writes on failure, and recompute
  affected pulses once after a successful commit.
- Use call-style components with colon-nested children.
- Use nested provider event blocks (`on event ...:`) with explicit capture
  lists for UI handlers.
- Use a Noctivue-branded theme by default; native variants may be requested.
- Cover nested layout, controls, interactions, styling, accessibility,
  lifecycle, and explicit native/custom/web projection.
- Make screens simpler without regressing runtime responsiveness or resource
  use; validate performance independently from source-code reduction.

## 2. Surface composition

A `surface` describes what appears for its typed inputs. Its body is a nested
tree of typed component calls. Container calls own their child blocks;
leaf calls accept typed properties. The compiler checks the expanded tree,
and diagnostics refer to the written component call and include its provider
expansion trace.

The four declaration roles, initial component forms, and common event names in
the provider catalog are approved. Property names, signatures, and this
illustrative body remain proposals; this pseudocode is not compiler-valid
evidence.

```nv
model Counter:
    value: 0

pulse doubled(counter: Counter) -> Int:
    counter.value * 2

surface CounterView(counter: Counter):
    column(gap: Space.Large):
        text(value: "Value: {counter.value}")
        text(value: "Doubled: {doubled(counter)}")
        button(label: "Add"):
            on tap [&mut counter](_event):
                counter.value: counter.value + 1

bind CounterView(Counter):
    window("Counter")
```

The public surface should avoid requiring application authors to assemble
flat widget arrays, numeric control IDs, parent IDs, or pixel rectangles for
ordinary screens. Absolute geometry remains an explicit escape hatch for
canvas/custom-scene work.

Container calls accept children in their indented block, in source order.
Leaf calls accept typed named properties. A reusable application component is
another `surface`; it composes in the same way as a package component. The
formatter may offer minimal, compact, and expanded renderings without changing
the component tree or meaning.

## 3. Proposed provider vocabulary

These are component/API families, not globally reserved words. The initial
form and event names below are approved; signatures and typed properties still
require implementation and validation. The existing
`stdlib/gui` and `libs/gui` already contain many corresponding runtime and
library concepts. The provider should adapt those stable concepts where they
fit rather than reimplementing controls, themes, semantics, or platform
behavior as syntax-only logic.

| Family | Candidate forms and responsibilities |
|---|---|
| Layout and composition | `column`, `row`, `grid`, `stack`, `scroll`, `lazy_column`, `card`, `spacer`; explicit `positioned` and `canvas` escape hatches |
| Content | `text`, `heading`, `paragraph`, `icon`, `image`, `divider`, `progress` |
| Common controls | `button`, `text_field`, `text_area`, `check_box`, `radio_button`, `switch`, `slider`, `select`, `dialog` |
| Advanced library components | menus, tables, trees, charts, date/time/file/color pickers, and other reusable package surfaces |
| Interaction | nested `on` blocks for `tap`, `change`, `submit`, `focus_change`, and `pointer_move`; accessibility actions remain component-typed |
| Identity and lifecycle | stable string `key` properties for retained identity; mount/dispose ownership follows the bound surface |
| Appearance | a root theme selection, typed spacing/color/typography/shape tokens, component variants, and local typed overrides |
| Accessibility | semantic roles, labels, values, actions, grouping, and focus behavior on the same component tree |
| Platform projection | a typed request for native-control or custom-scene rendering where applicable; semantic web components project to DOM |

The proposed first complete component set is the layout, content, and common
control rows above. Advanced controls can remain reusable library `surface`s
until their semantics and backend behavior are ready; they need not become
special syntax.

### Properties and layout values

- Properties are named and statically typed. Common properties include
  `key`, `width`, `height`, `min_width`, `max_width`, `padding`, `gap`,
  `alignment`, `enabled`, `visible`, and accessibility metadata where the
  component cannot infer it.
- Layout uses logical constraints and intrinsic sizing, not integer pixel
  rectangles. Candidate size values are `Fill`, `Fit`, fixed logical sizes,
  and bounded min/max constraints. Spacing and typography use named tokens.
- Component-specific values use closed typed variants, for example
  `ButtonStyle.Primary`, rather than magic strings.
- A component accepts only properties in its typed contract. Unknown,
  duplicate, or incompatible properties are source diagnostics.
- Layout containers expose only the properties they use: `column` and `row`
  accept `gap`, `padding`, and alignment; `grid` accepts track definitions
  and `gap`; `stack` accepts alignment; `scroll` accepts its axis and content.
- Common controls require labels for interactive semantics. Text inputs accept
  a typed value, placeholder, enabled state, and change/submit events;
  toggles expose a Boolean value; sliders expose typed bounds and value.
  Exact field names remain part of the catalog review.

### Repeated children and identity

Ordinary static children may use deterministic tree-position identity.
Children produced from a changing collection must supply a stable `key`,
usually from domain identity, so insertion, deletion, or reordering preserves
the intended retained state. Sibling keys must be unique; a duplicate
discovered while constructing a dynamic tree fails that construction before
commit and identifies the key source.

The existing core `for item in items:` form may produce a sequence of child
nodes inside a `surface`; each repeated child must supply its stable string
`key`. Static children do not need to repeat a positional key.

## 4. Events and model transactions

The selected event surface uses typed nested provider blocks, not new core
keywords. It gives handlers the colon-and-indentation body style and explicit
capture lists:

```nv
button(label: "Add"):
    on tap [&mut counter](_event):
        counter.value: counter.value + 1
```

An event block's parameter list is typed by the component's event contract;
for example, a text-change block receives a typed change value. The provider
lowers the block to a scoped callback and enforces the declared captures.
The supported common event names are `tap`, `change`, `submit`,
`focus_change`, and `pointer_move`; each component exposes only the events
that make sense for its role. A component may have at most one handler per
event at a call site.

The provider lowers a callback into an event handler associated with the
mounted model transaction. A mutable model capture is valid only for the
mounted lifetime and the event turn; it cannot escape into a longer-lived
task. Handlers for a model are serialized by the runtime. Model writes are
staged and become visible only after a successful handler; an error discards
the staged writes and reports the failure to the host. External effects
already performed are not rolled back.

Candidate events and payloads:

| Event | Payload |
|---|---|
| tap | `TapEvent` |
| change | Component-specific typed change, such as `TextChange` or `ToggleChange` |
| submit | `SubmitEvent` |
| focus change | `FocusChange` |
| pointer move | `PointerMove` |
| accessibility action | The action declared by the component's semantic contract |

Recommended v1 behavior is synchronous handlers returning either `Unit` or
`Result[Unit, UiError]`. `Err` rolls back staged model writes; asynchronous
work completes outside the transaction and posts a new event to the queue.
`await` is rejected inside a handler so a mutable transaction cannot survive a
suspension. The exact mapping of mutable captures onto transaction-local model
writes remains subject to implementation proof. The provider/typechecker must
lower model mutations into a transaction-local write set; it must never expose
eager writes to committed state and then claim to roll them back. An unwind
before commit drops the staged writes and follows core panic reporting. No
event handler may be presented as rolling back external I/O or other non-model
effects.

## 5. State, derived values, and lifecycle

- A mounted owner creates its `model`; removing the root `bind` disposes it.
- A `pulse` is pure. Its dependency graph is tracked, and cycles are compile
  errors.
- Handlers for a mounted model run one at a time. Events arriving during a
  transaction queue until it commits or rolls back.
- A successful handler publishes its model writes together, then affected
  pulses recompute once in dependency order against the committed state.
- A failed handler rolls back its model writes and does not recompute pulses
  from those writes; the failure is reported to the host.
- This transaction covers model state only. External I/O and other effects
  cannot be rolled back and must not be represented as atomic.
- A callback may capture only values whose lifetimes cover the mounted model.
- Events are normalized across pointer, keyboard, native-control, web, and
  accessibility input before dispatch.

## 6. Theme, accessibility, and platform projection

### Theme and styling

The default is `Theme.Noctivue`, a branded theme that follows system light/dark
preference. A root `bind` may select another registered theme, including
`Theme.Native` for platform-native control styling. The proposed typed token
families are `Space`, `Color`, `Typography`, `Shape`, and `Elevation`;
component variants such as `ButtonStyle.Primary` refer to these tokens. Local
overrides are typed and do not replace the inherited theme context.

The token names, numeric scales, palette, contrast rules, dark/high-contrast
behavior, and the exact way a `bind` selects a theme remain to be specified.
Accessibility preferences such as text scaling and reduced motion must be
honored by the UI runtime regardless of theme.

### Accessibility semantics

The semantic tree is derived from the same committed model version and
geometry as painting and hit testing. Standard controls infer role and name
from their type and visible label when possible. Icon-only controls require an
accessible name. Custom surfaces declare role, name, value, actions, and
focusability when those cannot be inferred. Semantics and focus behavior are
tested alongside visual output and interactions.

### Platform projection

One typed component tree is projected to native controls and/or a custom scene
on native targets, and to semantic DOM in the web target. A component may
request native-control or custom-scene mode when it needs a specific
projection. The registered component contract declares its supported
capabilities; unsupported explicit requests are actionable errors. Default
projection is component- and target-specific, is declared by the UI package,
and must not silently fall back to another renderer or a WebView.

The proposed component property is
`projection: Projection.Auto | Projection.Native | Projection.Custom`.
`Auto` uses the UI package's declared per-component/per-target mapping;
semantic components on web map to DOM, and explicitly custom web content maps
to a custom canvas when supported. An explicit unsupported request is an
error, never a fallback. Mixed native/custom z-order, clipping, input, and
accessibility must meet the existing native UI engine design's platform
gates.

## 7. Rewrite sketch: UI engine reference testbench

The current `examples/ui_engine_reference/lib/main.nv` demonstrates the
friction this DSL is meant to remove: it creates a flat widget array, computes
rectangles and responsive columns manually, rebuilds widgets to change
properties, repositions the whole array for scrolling, and centralizes events
in a large handler. The sketch below keeps its recognizable sections but
expresses them as a nested tree. It is design pseudocode, not compiler-valid
or pixel-parity evidence; names such as `card`, `lazy_column`, and the event
forms are proposed provider components.

```nv
archetype Metric:
    id: String
    title: String
    value: String

archetype DemoRow:
    id: String
    label: String

model Testbench:
    query: ""
    motion_enabled: true
    pointer_x: 0
    pointer_y: 0
    metrics: [
        Metric(id: "renderer", title: "RENDERER", value: "Skia GPU"),
        Metric(id: "density", title: "DENSITY", value: "1.0x / dp"),
        Metric(id: "font-scale", title: "FONT SCALE", value: "100%"),
        Metric(id: "layout", title: "LAYOUT", value: "Adaptive grid"),
        Metric(id: "a11y", title: "ACCESSIBILITY", value: "Semantic tree"),
        Metric(id: "scroll", title: "SCROLL ITEMS", value: "Virtualized list")
    ]
    rows: [
        DemoRow(id: "row-1", label: "Virtual row 1"),
        DemoRow(id: "row-2", label: "Virtual row 2"),
        DemoRow(id: "row-3", label: "Virtual row 3")
    ]

surface MetricCard(metric: Metric):
    card(key: metric.id):
        text(value: metric.title, style: Typography.Label)
        text(value: metric.value, style: Typography.Body)

surface ReferenceTestbench(state: Testbench):
    column(gap: Space.Large, padding: Space.Page):
        row(gap: Space.Medium):
            column():
                heading(value: "UI Engine Testbench")
                text(value: "Native • Noctivue theme • responsive layout")
            spacer()
            button(label: "Settings", style: ButtonStyle.Outlined)

        grid(min_cell_width: 168, max_columns: 6, gap: Space.Medium):
            for metric in state.metrics:
                MetricCard(key: metric.id, metric: metric)

        card(title: "Common controls"):
            row(gap: Space.Medium):
                button(label: "Filled", style: ButtonStyle.Filled)
                button(label: "Tonal", style: ButtonStyle.Tonal)
                button(label: "Outlined", style: ButtonStyle.Outlined)
            check_box(label: "Tri-state sample", value: false)
            switch(label: "Motion enabled", value: state.motion_enabled):
                on change [&mut state](change):
                    state.motion_enabled: change.value
            text_field(
                key: "validated-input",
                label: "Validated input",
                placeholder: "name@example.com",
                value: state.query
            ):
                on change [&mut state](change):
                    state.query: change.value

        card(title: "Virtualized scroll"):
            lazy_column(axis: Vertical, item_extent: 34, overscan: 1):
                for row in state.rows:
                    list_item(key: row.id, text: row.label)

        card(title: "Touch and event telemetry"):
            canvas(
                key: "pointer-pad",
                height: 72,
                accessible_name: "Pointer coordinate pad"
            ):
                on pointer_move [&mut state](point):
                    state.pointer_x: point.x
                    state.pointer_y: point.y
            text(value: "Pointer: {state.pointer_x}, {state.pointer_y} dp")

bind ReferenceTestbench(Testbench):
    window(title: "Android UI Engine Visual Reference Testbench")
```

The sketch uses three representative list rows; the full screen can feed the
same keyed `lazy_column` from its complete 20-row data source.

In this sketch, the responsive grid owns column calculation; the list owns
virtualization and stable identity; labels provide standard control semantics;
the root theme supplies typography and component styling; and event blocks
update only the captured model. The real runtime still owns rendering,
platform controls, scrolling physics, accessibility adapters, and custom
canvas behavior. A DSL can make use and migration of those libraries simpler,
but it cannot replace their backend implementations or prove feature parity
by syntax alone.

## 8. Layout, identity, and rendering

- Layout is semantic and constraint-based: spacing, alignment, intrinsic
  measurement, min/max constraints, and responsive behavior belong to the
  UI system rather than routine application-side rectangle arithmetic.
- The runtime owns final logical geometry and uses the same committed geometry
  for painting, hit testing, and accessibility bounds.
- Stable keys preserve node identity through compatible updates and
  reordering. Dynamic repeated children require stable keys; duplicate sibling
  keys fail tree construction before commit.
- Node removal detaches input and semantics and disposes owned resources after
  commit.

## 9. Performance and validation requirements

Shorter source is not itself a runtime optimization. The provider and runtime
must preserve the existing UI engine as the default and avoid turning
declarative syntax into repeated whole-tree reconstruction.

- A successful model transaction publishes one state version, then recomputes
  each affected `pulse` once in dependency order.
- Stable keys preserve retained node identity. Reconciliation updates only
  changed nodes and invalidates the smallest required phases; layout,
  semantics, hit testing, and painting share the committed geometry.
- `lazy_column` realizes only visible rows plus a bounded overscan region; it
  must not construct or lay out an unbounded collection in full.
- Cache stable measurements and display work according to the existing
  retained runtime contracts. Do not stringify or rebuild the whole UI tree
  per frame, and do not add a renderer thread or ABI change merely for syntax.
- Benchmark the old and new reference screens with the same data and event
  trace. Record cold and warm first-frame time, event/transaction latency,
  p50/p95/p99 frame time, allocations, peak memory, node creation/reuse, and
  visible-row count. Fix regressions before migrating UI libraries; claim a
  speedup only when measurements show one.

The following details are implementation gates, not permission to silently
change the approved semantics:

1. Verify the proposed first complete component set and its property contracts.
2. Verify callback error/async semantics and mutable captures can be
   implemented safely as transaction-local model writes.
3. Validate the initial themes, token types, scales, variants, and
   accessibility contrast behavior.
4. Validate the proposed projection property and default mappings.
5. Add tests for dynamic-child construction and key identity behavior.
6. Define provider metadata for formatter density, completion, hover,
   diagnostics, source mapping, and expansion traces.

If implementation proves any of these contracts ambiguous or incompatible with
the approved core/runtime design, stop at that decision and ask rather than
silently narrowing the DSL.

Implementation must add compiler/provider and diagnostics tests, formatter and
LSP coverage, editor highlighting/completion, and executable examples before
any broad UI source migration. Existing UI runtime behavior remains the
compatibility baseline until the new engine path is explicitly selected and
passes its own gates.

The UI DSL layer must not trigger an incidental native runtime ABI or renderer
rewrite. Keep the existing UI engine as the default path; new-engine behavior
remains opt-in and follows `trial/native_ui_engine_design.md`.
