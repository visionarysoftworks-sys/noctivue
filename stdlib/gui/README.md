# GUI Standard Library Foundation

This directory defines the platform-neutral data model for Noctivue GUI
programs.

| Module | Responsibility |
| --- | --- |
| `application.nv` | Application lifecycle and close-event handling |
| `window.nv` | Window configuration and state |
| `events.nv` | Window, keyboard, text, and pointer events |
| `canvas.nv` | Colors, geometry, and retained draw commands |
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
| `windows.nv` | Windows-native window, drawing, button, and event-loop adapter |

The platform-neutral modules describe GUI state and intent; they are not a
claim that every catalogued widget is currently rendered or interactive. The
GUI standard-library prerequisite, including dirty-state/layout caching,
ownership rules, and acceptance gates before remaining UI-M2 adapters, is
tracked in `docs/IMPLEMENTATION_PLAN.md` §11 and `docs/UI_SPEC.md` §7. On
Windows,
`windows.nv` connects to the native runtime backend: GDI renders retained
rectangles and text, while standard Win32 push buttons provide native
accessibility and keyboard focus. The event loop reports button IDs and window
closure. The first adapter supports one native window per process; operations
return zero on success and a nonzero Win32 status on failure. Other platform
adapters are not implemented yet.

The current core has headless layout/hit-test/control/pipeline models, not a
retained widget-tree layout cache or subtree invalidation engine. Resource
catalog entries are descriptions rather than acquired native resources, and
the Windows adapter still requires an explicit application loop; `ui.run(...)`,
deterministic native-resource ownership, and broader normalized OS input remain
open stdlib gates.

`examples/ui_m2/lib/main.nv` is a runnable Windows app that renders a themed
screen and updates it after a native button event.
`examples/ui_m2/lib/contract.nv` exercises the platform-neutral accessibility
contract without opening a native window. `library_contract.nv` is the
acceptance fixture for the broader widget and platform-neutral model APIs;
renderer support remains narrower than that catalog.

The modules are intentionally free-function based and avoid native handles.
That keeps Nightshade and other Noctivue applications independent of the
backend selected later.
