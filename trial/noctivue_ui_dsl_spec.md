# Noctivue UI DSL v1 Specification

Status: approved UI DSL v1 contract, 2026-12-30; implementation baseline.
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
- Use keyed row builders in `lazy_column`:
  `for item in items key item.id:`. Keys are unique `Int` or `String` values.
- Use provider capture syntax `copy expression as local` for copied handler
  values; this is not a globally reserved core keyword.
- Make the complete initial component table in section 3 normative for v1.
  Text inputs do not include the proposed `secret` or `error` properties.
- Use a Noctivue-branded theme by default; native variants may be requested.
- Cover nested layout, controls, interactions, styling, accessibility,
  lifecycle, and explicit native/custom/web projection.
- Make screens simpler without regressing runtime responsiveness or resource
  use; validate performance independently from source-code reduction.
- Provide shared UI value types through `import @ui`; spacing, color,
  typography, shape, elevation, tone, and theme members are symbolic typed
  references resolved by the active theme at runtime.
- Define `IconName` as a typed wrapper over the existing validated icon ID and
  catalog-resolution path. Define `AssetRef` as a provider-validated,
  project-relative asset reference; absolute paths and parent traversal are
  invalid.
- Require `import @ui` in every file that declares UI roles or uses UI
  components. This import exposes the standard UI vocabulary; ordinary module
  imports and other UI libraries remain available alongside it.
- Keep built-in UI usage concise. Icon and asset string literals are
  contextually wrapped and validated; dynamic values are validated by the
  provider before a tree is committed. Accessibility-critical labels remain
  explicit.
- Select the root theme with an optional named `theme:` argument on `bind`;
  omission selects `Theme.Noctivue`.

## 2. Surface composition

A `surface` describes what appears for its typed inputs. Its body is a nested
tree of typed component calls. Container calls own their child blocks;
leaf calls accept typed properties. The compiler checks the expanded tree,
and diagnostics refer to the written component call and include its provider
expansion trace.

The four declaration roles, the complete initial component/property/event
table in section 3, the keyed row-builder and copy-capture forms, and the
single-window bind contract are approved. Pseudocode remains non-executable
until compiler and runtime support passes the implementation gates.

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
    window(title: "Counter")
```

A v1 `bind` owns exactly one model instance and contains exactly one
`window(title: String, width: Float?, height: Float?)`.

The public surface should avoid requiring application authors to assemble
flat widget arrays, numeric control IDs, parent IDs, or pixel rectangles for
ordinary screens. Absolute geometry remains an explicit escape hatch for
canvas/custom-scene work.

Container calls accept children in their indented block, in source order.
Leaf calls accept typed named properties. A reusable application component is
another `surface`; it composes in the same way as a package component. The
formatter may offer minimal, compact, and expanded renderings without changing
the component tree or meaning.

## 3. Provider vocabulary

These are component/API families, not globally reserved words. The forms,
signatures, and typed properties in the normative table are approved and
require implementation and validation. The existing
`stdlib/gui` and `libs/gui` already contain many corresponding runtime and
library concepts. The provider should adapt those stable concepts where they
fit rather than reimplementing controls, themes, semantics, or platform
behavior as syntax-only logic.

| Family | Approved forms and responsibilities |
|---|---|
| Layout and composition | `column`, `row`, `grid`, `stack`, `scroll`, `lazy_column`, `card`, `spacer`; explicit `positioned` and `canvas` escape hatches |
| Content | `text`, `heading`, `paragraph`, `icon`, `image`, `divider`, `progress` |
| Common controls | `button`, `text_field`, `text_area`, `check_box`, `radio_button`, `switch`, `slider`, `select`, `dialog` |
| Advanced library components | menus, tables, trees, charts, date/time/file/color pickers, and other reusable package surfaces |
| Interaction | nested `on` blocks for `tap`, `change`, `submit`, `focus_change`, and `pointer_move`; accessibility actions remain component-typed |
| Identity and lifecycle | keyed `lazy_column` rows use stable `Int` or `String` keys; mount/dispose ownership follows the bound surface |
| Appearance | a root theme selection, typed spacing/color/typography/shape tokens, component variants, and local typed overrides |
| Accessibility | semantic roles, labels, values, actions, grouping, and focus behavior on the same component tree |
| Platform projection | a typed request for native-control or custom-scene rendering where applicable; semantic web components project to DOM |

The first complete v1 component set is the layout, content, and common control
rows above. Advanced controls can remain reusable library `surface`s until
their semantics and backend behavior are ready; they need not become special
syntax.

### Normative v1 component contracts

Lengths are logical-pixel `Float` values. A `?` marks an optional property.
Components accept no properties beyond those listed; unknown, duplicate, or
wrongly typed properties are diagnostics. `Choice` has `id: String` and
`label: String`, with unique IDs.

| Form | Properties | Children | Events |
|---|---|---|---|
| `column`, `row` | `gap: Space?`, `padding: Space?` | many | |
| `grid` | `columns: Int`, `gap: Space?` | many | |
| `stack` | none | many | |
| `scroll` | none | one | |
| `lazy_column` | `gap: Space?`; keyed `for` builder | one per item | |
| `card` | `padding: Space?` | many | |
| `spacer` | `size: Float?` | none | |
| `positioned` | `x: Float`, `y: Float`; only inside `stack` | one | |
| `canvas` | `width: Float`, `height: Float`, `label: String` | none | `tap`, `pointer_move` |
| `text` | `value: String`, `tone: Tone?` | none | |
| `heading` | `value: String`, `level: Int?` | none | |
| `paragraph` | `value: String` | none | |
| `icon` | `name: IconName`, `label: String?` | none | |
| `image` | `source: AssetRef`, `alt: String`, `width: Float?`, `height: Float?` | none | |
| `divider` | none | none | |
| `progress` | `value: Float?`, `label: String?` | none | |
| `button` | `label: String`, `enabled: Bool?` | none | `tap`, `focus_change` |
| `text_field` | `value: String`, `label: String`, `enabled: Bool?`, `placeholder: String?` | none | `change`, `submit`, `focus_change` |
| `text_area` | `value: String`, `label: String`, `enabled: Bool?`, `rows: Int?`, `placeholder: String?` | none | `change`, `focus_change` |
| `check_box`, `switch` | `checked: Bool`, `label: String`, `enabled: Bool?` | none | `change`, `focus_change` |
| `radio_button` | `selected: Bool`, `label: String`, `enabled: Bool?` | none | `change` (only `true`), `focus_change` |
| `slider` | `value: Float`, `min: Float`, `max: Float`, `label: String`, `step: Float?`, `enabled: Bool?` | none | `change`, `focus_change` |
| `select` | `value: String`, `options: List[Choice]`, `label: String`, `enabled: Bool?` | none | `change`, `focus_change` |
| `dialog` | `open: Bool`, `title: String` | many | `change` (only `false`) |

`lazy_column` accepts only a row builder of the form
`for item in items key key_expression:`. The expression must produce a stable
`Int` or `String` key, unique within that list. A key preserves row identity,
focus, and scroll position across reorder; rows have no local state.

The `icon` and `image` properties accept validated `IconName` and `AssetRef`
values. A string literal is accepted as concise shorthand (`icon(name:
"search")`, `image(source: "assets/logo.png", alt: "Logo")`) and is validated
at compile time. Dynamic strings use the same provider wrappers and are
validated during tree construction before commit. Absolute paths, drive-qualified
paths, and any path containing a `..` segment are invalid.

### Properties and layout values

- Properties are named and statically typed, and each component accepts only
  the properties in the normative v1 table. A `key` is supplied by the
  `lazy_column` row builder, not as a general component property.
- Layout uses logical-pixel `Float` sizes and intrinsic sizing, not integer
  pixel rectangles. Spacing and typography use named tokens.
- Component-specific values use the closed types in the normative table,
  rather than magic strings.
- A component accepts only properties in its typed contract. Unknown,
  duplicate, or incompatible properties are source diagnostics.
- Layout containers expose only the properties in the normative table:
  `column` and `row` accept `gap` and `padding`; `grid` accepts `columns` and
  `gap`; `stack` and `scroll` have no properties in v1.
- Common controls require labels for interactive semantics. Text inputs accept
  a typed value, placeholder, enabled state, and the events in the normative
  table. The proposed `secret` and `error` properties are deferred from v1;
  toggles expose a Boolean value; sliders expose typed bounds and value.

### Repeated children and identity

Ordinary static children may use deterministic tree-position identity.
Children produced from a changing collection must supply a stable `key`,
usually from domain identity, so insertion, deletion, or reordering preserves
the intended retained state. Sibling keys must be unique; a duplicate
discovered while constructing a dynamic tree fails that construction before
commit and identifies the key source.

The provider-specific `for item in items key key_expression:` form is valid
inside `lazy_column` and creates one child per item. The key expression must
produce a stable `Int` or `String`, unique within that list. Static children
do not need keys.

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
Capture lists accept `&mut model` and copied expressions written
`copy expression as local`; the expression must have a `Copy` type. The local
name is available only in the handler. A copied value is captured when the
handler is constructed, and a rebuilt keyed row replaces its handler capture
with the current row value. If the copied expression itself uses `as` for a
cast, parenthesize that expression so it is distinct from the capture alias.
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

Event payloads:

| Event | Payload |
|---|---|
| tap | `TapEvent {}` |
| change | `ChangeEvent[T] { value: T }` |
| submit | `SubmitEvent { value: String }` |
| focus change | `FocusEvent { focused: Bool }` |
| pointer move | `PointerEvent { x: Float, y: Float }` |
| accessibility action | The action declared by the component's semantic contract |

Controls are controlled by their model values. A `change` event requests a
new value; if its handler does not commit that value, or returns `Err`, the
control is restored from the committed model state.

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

`Theme.Noctivue` is the default and follows the operating system's light/dark
preference. A root may select another registered theme with
`bind Surface(Model, theme: Theme.Native):`; omitting `theme` selects
`Theme.Noctivue`. `Theme.Native` requests host-native styling only where a
registered target/component adapter supports it; unsupported requests are
errors, not silent custom-renderer fallbacks.

The v1 token names and values reuse the existing GUI theme foundations:

| Family | Members and values |
|---|---|
| `Space` | `XSmall=4`, `Small=8`, `Medium=12`, `Large=20`, `XLarge=32`, `XXLarge=48` logical pixels |
| `Color` | `Background`, `Surface`, `Foreground`, `Muted`, `Accent`, `Border`, `Danger`, `Success`, `Warning`, `Focus`; light/dark palettes use the corresponding `gui_theme_engine` values |
| `Typography` | `Caption`, `Body`, `Subtitle`, `Title`, `Display`; system UI font, respectively size/line-height/weight `12/16/400`, `14/20/400`, `16/24/500`, `22/28/600`, `32/40/700` |
| `Shape` | `Small=3`, `Medium=6`, `Large=12` logical-pixel corner radii |
| `Elevation` | `Flat=0`, `Low=2`, `High=8` |
| `Tone` | `Default` uses foreground; `Muted`, `Primary`, `Danger`, `Success`, and `Warning` use the matching semantic color |

Light and dark color palettes use the ten semantic colors in
`libs/gui/theme-engine/lib/palette.nv`. Local overrides are typed and do not
replace inherited theme context. Component variants are not properties in the
v1 component table.

Built-in themes target WCAG AA contrast: at least 4.5:1 for normal text and
3:1 for large text and non-text controls/indicators. Authored custom colors
are not silently rewritten; themes that fail these thresholds produce
diagnostics. When the operating system requests high contrast, the runtime uses
its high-contrast system colors and honors text scaling and reduced-motion
preferences.

### Accessibility semantics

The semantic tree is derived from the same committed model version and
geometry as painting and hit testing. Standard controls infer role and name
from their type and visible label when possible. Icon-only controls require an
accessible name. Custom surfaces declare role, name, value, actions, and
focusability when those cannot be inferred. Semantics and focus behavior are
tested alongside visual output and interactions.

### Platform projection

One typed component tree is projected according to the UI package's registered
per-component/per-target capability. In v1, native `Auto` uses the existing
retained custom-scene renderer; web `Auto` maps semantic components to DOM.
Custom-scene web projection is available only where a canvas adapter is
registered. A component may explicitly request `Native` or `Custom`; an
unsupported request is an actionable error and never silently falls back to
another renderer or a WebView.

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
expresses them as a nested tree. It is contract pseudocode, not compiler-valid
or pixel-parity evidence.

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
    selected_row: ""
    motion_enabled: true
    pointer_x: 0.0
    pointer_y: 0.0
    rows: [
        DemoRow(id: "row-1", label: "Virtual row 1"),
        DemoRow(id: "row-2", label: "Virtual row 2"),
        DemoRow(id: "row-3", label: "Virtual row 3")
    ]

surface MetricCard(metric: Metric):
    card():
        text(value: metric.title)
        text(value: metric.value)

surface ReferenceTestbench(tb: Testbench):
    column(gap: Space.Large, padding: Space.Page):
        row(gap: Space.Medium):
            column():
                heading(value: "UI Engine Testbench")
                text(value: "Native • Noctivue theme • responsive layout")
            spacer()
            button(label: "Settings")

        grid(columns: 6, gap: Space.Medium):
            MetricCard(metric: Metric(id: "renderer", title: "RENDERER", value: "Skia GPU"))
            MetricCard(metric: Metric(id: "density", title: "DENSITY", value: "1.0x / dp"))
            MetricCard(metric: Metric(id: "font-scale", title: "FONT SCALE", value: "100%"))
            MetricCard(metric: Metric(id: "layout", title: "LAYOUT", value: "Adaptive grid"))
            MetricCard(metric: Metric(id: "a11y", title: "ACCESSIBILITY", value: "Semantic tree"))
            MetricCard(metric: Metric(id: "scroll", title: "SCROLL ITEMS", value: "Virtualized list"))

        card(padding: Space.Medium):
            row(gap: Space.Medium):
                button(label: "Filled")
                button(label: "Tonal")
                button(label: "Outlined")
            check_box(label: "Two-state checkbox", checked: false)
            switch(label: "Motion enabled", checked: tb.motion_enabled):
                on change [&mut tb](change):
                    tb.motion_enabled: change.value
            text_field(
                label: "Validated input",
                placeholder: "name@example.com",
                value: tb.query
            ):
                on change [&mut tb](change):
                    tb.query: change.value

        card(padding: Space.Medium):
            lazy_column(gap: Space.Small):
                for demo_row in tb.rows key demo_row.id:
                    row(gap: Space.Small):
                        text(value: demo_row.label)
                        button(label: "Select"):
                            on tap [&mut tb, copy demo_row.id as row_id](_event):
                                tb.selected_row: row_id
            text(value: "Selected: {tb.selected_row}")

        card(padding: Space.Medium):
            canvas(
                width: 240.0,
                height: 72.0,
                label: "Pointer coordinate pad"
            ):
                on pointer_move [&mut tb](point):
                    tb.pointer_x: point.x
                    tb.pointer_y: point.y
            text(value: "Pointer: {tb.pointer_x}, {tb.pointer_y} dp")

bind ReferenceTestbench(Testbench):
    window(title: "Android UI Engine Visual Reference Testbench")
```

The sketch uses three representative list rows; the full screen can feed the
same keyed `lazy_column` from its complete 20-row data source.

In this sketch, the grid owns column layout; the list owns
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

1. Implement and validate the approved first component set and its property
   contracts; `secret` and `error` text-input properties remain deferred.
2. Verify callback error/async semantics and mutable captures can be
   implemented safely as transaction-local model writes.
3. Implement and test the approved theme/token tables, theme selection, and
   accessibility contrast behavior.
4. Implement and test the approved projection property and per-target
   capability errors.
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
