# GUI Standard Library Foundation

This directory defines the platform-neutral data model for Noctivue GUI
programs.

| Module | Responsibility |
| --- | --- |
| `application.nv` | Managed window lifecycle, event handlers, and retained-tree loop |
| `window.nv` | Window configuration and state |
| `events.nv` | Window, keyboard, text, and pointer events |
| `canvas.nv` | Colors, geometry, retained draw commands, and clip scopes |
| `layout.nv` | Constraints, flex sizing, insets, and deterministic linear slots |
| `hit_test.nv` | Clipping intersections, topmost pointer targeting, and DPI conversion |
| `controls.nv` | Button/toggle/text-input/modal state transitions and keyboard focus order |
| `pipeline.nv` | Dirty-state flags and checked event-to-present frame ordering |
| `theme.nv` | Light and dark color palettes |
| `design.nv` | Shared light/dark design tokens, density, emphasis, and widget styles |
| `widget.nv` | Composable widget descriptions, semantic roles, names, focusability, and state |
| `responsive.nv` | Breakpoints, layout constraints, and responsive sizing decisions |
| `forms.nv` | Field metadata, validation results, and form submission state |
| `navigation.nv` | Route, tab, menu, and breadcrumb state |
| `feedback.nv` | Overlay, dialog, and loading/empty/error status models |
| `motion.nv` | Motion preferences and reduced-motion duration policy |
| `accessibility.nv` | Focus-target checks and app-wide accessibility preferences |
| `data.nv` | Sorting and pagination state |
| `assets.nv` | Asset catalog plus system/bundled font specifications |
| `fonts.nv` | Explicit system-font acquire, draw, and release on Windows |
| `windows.nv` | Windows-native window, widget drawing, blocking event wait, and controls |
| `renderer.nv` | Platform-neutral widget-to-draw-command generation |
| `retained.nv` | Parent-ordered retained nodes with cached layout and draw lists |

The platform-neutral modules describe GUI state and intent; they are not a
claim that every catalogued widget is currently rendered or interactive.
`renderer.nv` creates clipped basic surfaces, borders, labels, and toggle
markers. `retained.nv` caches layout and draw lists and supports subtree
invalidation. Windows `render_widgets` submits those basic visuals through GDI.
`application.run(...)` opens a window, renders once, waits without busy-spinning,
and closes on a close event. `application.run_with_handler(...)` delivers
decoded events to a named function, threads the current widget list through
updates, redraws the returned list, and propagates handler errors while closing
the window. The handler API supports named, non-capturing functions and
widget-list state. `application.run_retained_with_handler(...)` accepts a
`RetainedTree`, resolves layout after size changes, reuses cached per-node draw
commands, and skips presentation when events leave the tree unchanged. It
redraws the cached full command stream after invalidation. The handler API
supports named, non-capturing functions; general closure captures and arbitrary
application-state types are not supported yet. The first adapter supports one native window per process;
operations return zero on success and a nonzero Win32 status on failure. Other
platform adapters are not implemented yet.

The Windows drawing API supports nested `push_clip` / `pop_clip` scopes.
Unbalanced scopes are explicit frame errors and are never silently discarded.
Geometry and layout APIs validate rectangles, constrain overflow-prone math,
and expose checked hit-testing and clipping operations.
The frame model consumes layout invalidation after layout resolution while
preserving the resulting paint invalidation. Text-input state supports a
character-indexed caret, insertion, Left/Right/Home/End navigation, and
Backspace/Delete. Range-based slider, number-field, and progress-bar
constructors return `Result`; inverted ranges are explicit errors and values
outside a valid range are clamped.

The retained-tree cache is connected to the managed Windows loop and has
headless invalidation plus native-build coverage. Private fonts and BMP images
have explicit Windows ownership APIs; bundled-resource lifetime integration,
broader image formats, and cross-platform resource backends remain open. Live
interactive Win64 acceptance—especially DPI changes and active IME
composition—has not been performed.

`examples/ui_m2/lib/main.nv` is a runnable Windows app that renders a themed
screen and updates it after a native button event. `orbit_desk.nv` is a
retained-tree sample: press Space to send a simulated uplink ping, or Enter to
reset its status.
`examples/ui_m2/lib/contract.nv` exercises the platform-neutral accessibility
contract without opening a native window. `library_contract.nv` is the
acceptance fixture for the broader widget and platform-neutral model APIs;
renderer support remains narrower than that catalog.

The modules are intentionally free-function based and avoid native handles.
That keeps Nightshade and other Noctivue applications independent of the
backend selected later.
