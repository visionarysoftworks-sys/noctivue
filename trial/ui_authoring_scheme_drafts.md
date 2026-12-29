# Noctivue UI Authoring: Two Drafts

Status: discussion drafts, 2026-12-29. Draft 2 is conceptual pseudocode, not
syntax that the current compiler accepts.

## Finding

The main problem is not that Noctivue's general-purpose language is untidy.
The UI libraries make application code assemble low-level rendering and
platform details itself. There is no single, integrated authoring model that
starts with a screen and its state, then owns composition, layout, appearance,
events, and semantics together.

The current examples demonstrate two different ends of that problem:

* `examples/ui_m2/lib/main.nv` uses imperative native-window calls, integer
  control IDs, explicit status checks, manual drawing, and a hand-written
  event loop.
* `examples/ui_engine_reference/lib/main.nv` uses a higher-level `Widget`
  record, but still calculates pixel rectangles, appends a flat widget list,
  moves and hides widgets for scrolling, and reconstructs widget state in an
  event handler.

The reference example is a feature testbench, not a finished product screen;
its visual density is not evidence that Noctivue cannot produce polished UI.
It does show how much geometry, state, and styling application authors must
coordinate to get a result.

## Draft 1: Today's scheme and its complications

### What an author has to choose and coordinate

There are several UI layers, but they do not yet compose into one consistent
way to write an app:

1. **Imperative platform API.** `gui::windows` opens the window, creates
   controls by ID and rectangle, reads values, and waits for events. The app
   must check native status codes and close resources on each failure path.
2. **Flat widget descriptions.** `gui::widget` exposes many widget kinds, but
   each `Widget` has bounds and properties rather than nested children. A
   screen is commonly a `[Widget]`; app code computes rectangles and builds
   the list with repeated appends.
3. **A separate retained API.** `gui::retained` adds explicit node IDs,
   `parent_id`, layout specs, and constraints. Authors manually add nodes in
   parent-first order. The widget description itself still does not express
   nesting, so the tree and layout inputs have to be kept in sync.
4. **Styling and platform adapters.** Theme tokens exist, but the example
   explicitly wraps individual widgets with Material styling and typography
   helpers. Native controls, custom drawing, and the web DOM are backend
   concerns that the app author can encounter as separate APIs.

### Why the code feels laborious

| Source-level friction | Evidence in the current scheme | Effect on the author |
| --- | --- | --- |
| Geometry is the default input | Widget constructors take `Rect`; the reference screen calculates every position and size. | Responsive layout, text growth, spacing, and scrolling become arithmetic and special cases. |
| Layout is detached from content | `Widget` has no child list. `RetainedTree` requires numeric IDs and a separate parent/layout/constraint record for every node. | The app maintains parallel lists and identity/geometry bookkeeping instead of expressing a nested screen. |
| Layout vocabulary is incomplete or disconnected | `gui::layout::linear_slot` divides available space evenly. Separate `flagship/layout-flex` and `layout-grid` utilities return rectangles, but are not yet an integrated widget-tree authoring API. | Authors either use fixed coordinates or manually connect layout results to widgets; intrinsic sizing and common alignment decisions remain visible in app code. |
| State is duplicated across presentation records | `WidgetState` contains fields for text, selection, range, visibility, focus, hover, pressed state, and more. `with_*` helpers rebuild the record; callers may reconstruct the entire state to change one field. | Simple interactions create verbose, error-prone updates and make it easy to accidentally overwrite unrelated state. |
| Events operate at the wrong level | `run_with_setup_and_handler` passes and returns the whole widget array. The reference app performs scrolling, visibility, focus, interaction, and pointer-text updates in one large event handler. | Behavior is mixed with layout and rendering; updates can move or rebuild more UI than the action requires. |
| Styling is opt-in and repetitive | Material 3 exposes tokens and helpers such as `styled_button`, `card_style`, and `with_text_size`; the app applies these around constructors and manages a font set separately. | A theme can exist without being consistently used; authors must know which helper to apply to each widget to get a coherent result. |
| Accessibility is extra wiring | Widgets have roles and names, and the runtime registers semantics, but authors still need to supply useful labels and keep them aligned with visible state and hierarchy. | A visually present control can be poorly described or poorly grouped unless the author remembers a second representation. |
| Escape hatches are easy to mistake for the main path | The low-level native example draws labels at coordinates, creates controls by numeric ID, then manually translates events into redraws. | The first UI an author learns encourages one-off imperative screens instead of reusable components. |

The distinction matters: `gui::retained` and the web adapter are useful runtime
pieces, but their existence does not make the current authoring experience
declarative. The application still supplies most of the tree, geometry,
updates, and styling work.

### Sketch of the current style

This abbreviated example reflects the current reference screen; it is not
recommended new syntax:

```noct
var widgets: [Widget] = []
widgets = list_append_builtin(
    widgets,
    m3_button(ui.canvas.rect(28, 482, 110, 40), "Filled", theme, FilledButton),
)
widgets = list_append_builtin(
    widgets,
    ui.widget.text_field(ui.canvas.rect(28, 578, width - 56, 40), "Name", "name@example.com"),
)

ui.run_with_setup_and_handler(
    title, width, height, widgets, theme.colors.background,
    prepare_widgets, on_event,
)
```

The surrounding code then computes responsive columns, assigns coordinates,
handles pointer and wheel events, shifts widgets, toggles visibility, updates
state, refreshes accessibility, and reapplies typography.

## Draft 2: A Noctivue-style declarative UI

### Concept

Make a screen a typed description of **what** appears, with layout, theme, and
actions expressed at the point where they matter. Keep Noctivue's familiar
building blocks—`struct`, `enum`, functions, explicit `match`, and explicit
errors—rather than importing a JavaScript component model, a class hierarchy,
or a browser runtime.

The core model would be:

```text
UI = view(committed_state)
event -> typed action -> state update -> new view
```

The engine owns stable keyed identity, reconciliation, layout, hit testing,
and semantic-tree updates. Application code owns domain state and the
transition from an action to new state.

### Illustrative screen

The following is pseudocode to communicate the design. `View`, `Column`,
`TextField`, `Button`, `Space`, and the event clauses are proposals; they are
not current compiler or standard-library features.

```noct
struct ProjectState:
    name: String
    saved: Bool

enum ProjectAction:
    NameChanged(String)
    SavePressed()

fn project_screen(state: ProjectState) -> View:
    Screen {
        theme: Theme::Product,
        content: Column {
            key: "project-screen",
            padding: Space::Page,
            gap: Space::Large,
            children: [
                Heading {
                    text: "Project",
                    level: HeadingLevel::Page,
                },
                TextField {
                    key: "project-name",
                    label: "Project name",
                    value: state.name,
                    on_change: action ProjectAction::NameChanged(value),
                },
                Button {
                    label: "Save",
                    style: ButtonStyle::Primary,
                    on_press: action ProjectAction::SavePressed(),
                },
                Text {
                    value: if state.saved { "Saved" } else { "" },
                    tone: TextTone::Status,
                },
            ],
        },
    }

fn update_project(state: ProjectState, action: ProjectAction) -> ProjectState:
    match action:
        NameChanged(name):
            ProjectState { name: name, saved: false }
        SavePressed():
            ProjectState { name: state.name, saved: true }
```

The intended improvement is visible in the example: there are no pixel
rectangles, native control IDs, manual widget-array appends, event-loop code,
or manual accessibility registration in the screen.

### Design rules for the proposal

* **One nested view tree.** `Column`, `Row`, `Grid`, `Stack`, and `Scroll`
  contain children. Keys are explicit where identity must survive insertions
  or reordering; routine nodes do not require manually assigned integer IDs.
* **Semantic layout first.** Layout uses spacing tokens, alignment, intrinsic
  measurement, min/max constraints, and responsive rules. Absolute geometry is
  reserved for an explicit `Canvas` or `Positioned` escape hatch.
* **Good defaults, visible choices.** A screen selects a Noctivue or
  Material-derived theme once. Components use named variants and typography
  roles; per-property styling is available when needed, not required for
  every control to look intentional.
* **Actions instead of whole-tree callbacks.** Controls emit typed actions.
  A plain update function handles them with exhaustive `match`; no new
  closure, trait, or object system is required for the first version.
* **State and view stay separate.** UI state is application data, not a
  bag of unrelated flags copied between every widget. The runtime commits a
  successful state/view update as one version and reconciles keyed nodes.
* **Semantics come from the same tree.** Standard controls derive roles and
  names from their labels; authors can override descriptions and grouping.
  Tests inspect semantics and interactions alongside pixels.
* **Native-first, with a real web backend.** The same semantic component
  model can project standard controls to Win32, GTK, or Android and custom
  content to Skia. Web maps it to semantic DOM. The native path does not use a
  WebView, and backend limitations remain explicit.
* **Progressive learning path.** A beginner learns `State`, `Action`, and one
  screen function. Reusable functions, responsive layouts, theme variants,
  and custom painting are introduced only as needed.

This direction fits the accepted architecture in
`trial/native_ui_engine_design.md`: one keyed component tree and committed
state, shared geometry and semantics, then explicit native/custom projections
and a separate DOM backend for web. It also avoids depending on closures or
traits that the current compiler does not yet provide.

### What this would improve—and what it cannot solve alone

The proposal removes routine coordinate arithmetic and lifecycle plumbing
from application code, makes state transitions reviewable, and gives the
design system a chance to provide coherent defaults. That should make common
screens easier to write and harder to make inaccessible or inconsistent.

Syntax alone will not make apps beautiful. Noctivue would still need a
deliberately designed theme, well-measured typography, spacing and density
rules, polished default controls, platform-aware behavior, and screenshot and
interaction tests. Visual consistency should come from those shared
components and tokens, not from forcing every platform into identical pixels.

## Questions for reviewing Draft 2

1. Should the primary screen syntax be record-like (`Column { ... }`) as
   shown, or function-like (`column([...])`) to stay even closer to current
   Noctivue calls?
2. Should a theme default to native platform appearance for standard controls,
   with Noctivue styling opt-in, or should Noctivue provide one branded default
   with explicit native variants?
3. Should ordinary app state remain fully explicit in `struct`/`enum`
   reducers, or should the first version also offer a small local-state
   convenience?

These are open design choices, not implementation commitments.

## Source evidence

* `stdlib/gui/widget.nv` — flat `Widget` record, explicit bounds, state, and
  `with_*` reconstruction helpers.
* `stdlib/gui/layout.nv` and `stdlib/gui/retained.nv` — separate layout specs,
  constraints, parent IDs, and retained-tree operations.
* `stdlib/gui/application.nv` — multiple run/setup/handler entry points and
  loops over full widget arrays or retained trees.
* `stdlib/gui/material3.nv` — theme tokens, explicit per-widget style helpers,
  and font-set lifecycle.
* `examples/ui_engine_reference/lib/main.nv` — manually calculated layout,
  flat list construction, scrolling, and state updates.
* `examples/ui_m2/lib/main.nv` — imperative native control and event-loop API.
* `flagship/layout-flex/lib/flex.nv` and `flagship/layout-grid/lib/grid.nv` —
  separate geometry utilities, not yet an integrated declarative view API.
* `trial/native_ui_engine_design.md` — accepted parallel-engine and
  native/custom/web architecture to preserve while redesigning the authoring
  surface.
