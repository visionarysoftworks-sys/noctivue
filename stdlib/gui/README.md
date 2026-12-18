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
| `images.nv` | Explicit BMP/PNG/JPEG/GIF/TIFF image acquire, draw, and release on Windows |
| `windows.nv` | Windows-native window, widget drawing, blocking event wait, and controls |
| `render_offset.nv` | Float render-only translation, independent of integer layout geometry |
| `text.nv` | Native text measurement and shaping capability facade |
| `renderer.nv` | Platform-neutral widget-to-draw-command generation |
| `retained.nv` | Parent-ordered retained nodes with cached layout and draw lists |

The platform-neutral modules describe GUI state and intent; they are not a
claim that every catalogued widget is currently rendered or interactive.
`renderer.nv` creates clipped surfaces, borders, labels, toggle and switch
markers, slider and progress visuals, and state-aware colors. Sensitive editable
values are masked in generated draw commands. `retained.nv` caches layout and
draw lists, supports subtree invalidation and removal, and tracks old/new bounds
for paint-only damage. Partial frames rebuild dirty nodes, then submit cached
commands only for nodes intersecting the damage rectangle, preserving draw
order so overlapping siblings are repainted correctly. The Windows loop bounds
invalidation and presentation to that region. Layout changes, resize, and
subtree removal request a full repaint. Windows `render_widgets` remains a
simpler direct path.
`application.run_with_setup(...)` calls a named preparation function after the
window opens and before the first render, allowing bundled fonts/images to be
acquired and bound to widgets with `widget.with_font(...)` or
`widget.with_image(...)`. Window teardown releases resources even if setup or
event handling fails. `images.acquire(...)` accepts an executable-relative asset
path; `windows.create_bundled_font(...)` returns a font handle that can be bound
to text widgets. The higher-level `fonts.acquire(assets.bundled_font(...))` path
provides the same ownership through a validated `FontSpec`.
`application.run_retained_with_setup_and_handler(...)` provides the equivalent
prepare-before-layout hook for retained trees.
`application.run(...)` opens a window, renders once, waits without busy-spinning,
and closes on a close event. `application.run_with_handler(...)` delivers
decoded events to a named function, threads the current widget list through
updates, redraws the returned list, and propagates handler errors while closing
the window. Pointer movement/down/up and focused Enter/Space update hover,
pressed, and checkbox/radio/switch state before the handler runs; hit testing
chooses the last enabled widget in draw order. `application.run_retained_with_handler(...)` accepts a
`RetainedTree`, resolves layout after size changes, reuses cached per-node draw
commands, and skips presentation when events leave the tree unchanged. It
redraws the cached full command stream after invalidation. The handler API
supports named, non-capturing functions; general closure captures and arbitrary
application-state types are not supported yet. Native adapters support one
window per process; calls return zero on success and a negative backend error
code on failure.

## Platform support

Windows is the implemented native backend. Linux and macOS have an
**experimental** software-rendered backend in `runtime-native::gui_native`
using Winit, softbuffer, fontdb, fontdue, and image. It is cross-target
compile-tested, but has not passed live-display acceptance; do not treat it as
release-supported. Winit's external event-loop pumping has platform-specific
tradeoffs, especially on macOS, where redraw work must remain synchronous.
Verify window creation, expose/resize redraws, DPI transitions, text input and
IME composition on actual Linux and macOS devices before relying on it.

Android NativeActivity support uses the same Winit and softbuffer renderer.
The adapter handles activity lifecycle, touch-to-pointer input, and bundled
asset access; the CLI now builds and signs a debug APK. No live-device
acceptance has been performed, and Android text input/IME composition remain
unverified. `examples/ui_m2/web/` contains a limited WASM-to-semantic-HTML
dashboard proof of concept; the managed `libs/ui` browser adapter and its
WCAG 2.2 AA acceptance are not implemented.

To graduate the experimental backend, exercise it on both operating systems:
open and expose windows, resize and move them between mixed-DPI displays,
confirm logical dimensions stay stable while scale events arrive, and verify
IME preedit/commit text plus candidate-window placement while editing at
different caret positions. Also compare regular, bold, and italic bundled
fonts against the requested styles. Keep the backend experimental until those
checks pass on real displays.

The Windows drawing API supports nested `push_clip` / `pop_clip` scopes.
Unbalanced scopes are explicit frame errors and are never silently discarded.
Geometry and layout APIs validate rectangles, constrain overflow-prone math,
and expose checked hit-testing and clipping operations.
`render_offset.set_render_offset(x, y)` translates native drawing, clipping,
images, and text by finite logical-coordinate offsets; the values are read at
render time and do not alter layout, hit testing, or retained bounds. Use
`clear_render_offset()` to restore the default origin. Offsets are process-wide
and apply to native GUI rendering on all supported backends. Win32 OS-backed
controls align to device pixels; the software renderer preserves fractional
pixel coverage for canvas content.
The frame model consumes layout invalidation after layout resolution while
preserving the resulting paint invalidation. Text-input state supports a
character-indexed caret, insertion, Left/Right/Home/End navigation, and
Backspace/Delete. Range-based slider, number-field, and progress-bar
constructors return `Result`; inverted ranges are explicit errors and values
outside a valid range are clamped.

The retained-tree cache and partial presentation path have contract and
native-build coverage. `noct build` copies a project-root `assets/` directory
beside the executable; bundled font and image paths are relative to that
directory, and the runtime rejects traversal outside it. Private fonts and
BMP/PNG/JPEG/GIF/TIFF images have explicit Windows ownership APIs and are
released on window teardown. The Windows image adapter uses GDI+ to preserve image alpha while drawing.
The experimental Linux/macOS renderer uses software pixel buffers, queries
system font faces by family/weight/style, and synthesizes a weight or italic
fallback when an exact face is unavailable. Font shaping and variable-axis
fidelity are not guaranteed. Live interactive Win64 acceptance—especially DPI
changes and active IME composition—and live Linux/macOS acceptance remain open.

`examples/ui_m2/lib/main.nv` is a runnable Windows app that renders a themed
screen and updates it after a native button event. `orbit_desk.nv` is a
retained-tree sample: press Space to send a simulated uplink ping, or Enter to
reset its status.
`examples/ui_m2/lib/contract.nv` exercises the platform-neutral accessibility
contract without opening a native window. `library_contract.nv` is the
acceptance fixture for the broader widget and platform-neutral model APIs;
renderer visuals and native interaction remain narrower than the widget
catalog.

The modules are intentionally free-function based and avoid native handles.
That keeps Nightshade and other Noctivue applications independent of the
backend selected later.
