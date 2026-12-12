# Noctivue Standard Library Catalog

This is a documentation catalog, not a package registry index. The planned
registry layout uses a dedicated signed index for stdlib packages and a
separate index for first-, second-, and third-party packages. Neither index
has been created; registry publication is intentionally deferred.

The standard library is organized by capability. API availability and backend
support differ by module; consult each module's documentation and tests before
assuming that a declaration is implemented by every runtime.

| Area | Location | Purpose |
| --- | --- | --- |
| Core language helpers | `core/`, `option/`, `result/` | Common types, conversions, and result/option helpers |
| Collections | `collections/` | List and iterator utilities |
| Text and encoding | `strings/`, `encoding/` | String operations and data encoders/parsers |
| Math and numbers | `math/`, `numbers/` | Numeric operations and constants |
| Files and processes | `fs/`, `io/`, `process/`, `env/` | Host files, streams, processes, and environment |
| Networking and databases | `net/`, `db/` | HTTP and database interfaces |
| Diagnostics and resilience | `error/`, `log/`, `observability/`, `resilience/` | Errors, logging, telemetry, and recovery helpers |
| Concurrency and time | `concurrency/`, `time/` | Tasks and time utilities |
| Testing | `testing/` | Assertions and test support |
| GUI | [`gui/`](gui/README.md) | Platform-neutral widgets, layout, interaction, accessibility, assets, and the initial Windows renderer adapter |

## GUI modules

The GUI foundation is imported from `gui::<module>`. Its current modules are:

| Module | Public responsibility |
| --- | --- |
| `application` | Application state and close-event model |
| `window` | Platform-neutral window configuration and state |
| `events` | GUI, window, keyboard, text/IME, and pointer event types |
| `canvas` | Color, geometry, and draw-command data |
| `layout` | Insets, constraints, flex sizing, and linear slots |
| `hit_test` | Bounds, clipping intersections, z-order targeting, and DPI conversion |
| `controls` | Headless button, toggle, text-input, modal, and focus transitions |
| `pipeline` | Dirty flags and checked frame-phase transitions |
| `theme`, `design` | Palettes, design tokens, and widget styles |
| `widget` | Semantic widget catalog and composable descriptions |
| `responsive` | Breakpoints and responsive sizing models |
| `forms`, `navigation`, `feedback`, `data` | Common application-level state models |
| `motion`, `accessibility` | Reduced-motion policy, focus, and accessibility metadata |
| `assets` | Asset catalog and system/bundled font specifications |
| `windows` | Initial Win32/GDI window, drawing, button, and event-loop adapter |

The widget catalog and platform-neutral models are broader than the active
renderer. See [`gui/README.md`](gui/README.md) for implemented behavior and
remaining stdlib gates; browser and Android adapters are separate UI-M2 work.
