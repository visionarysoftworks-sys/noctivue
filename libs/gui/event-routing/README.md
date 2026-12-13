# gui_event_routing

Normalized pointer, keyboard, text, resize, and lifecycle events with
deterministic capture/target/bubble routing, propagation, and cancellation for
the Noctivue GUI feature libraries. It is deliberately **renderer-free**: no
drawing, window handles, hit testing, or native event queue lives here. An
adapter decodes platform input into `event::Event` values and picks the target
`path::RoutePath`; this package normalizes, plans, and dispatches them.

Version `0.0.1` is the first contract. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports four namespaces:

| Namespace | What it provides |
| --- | --- |
| `event` | `EventKind`, `PointerButton`, `PointerAction`, `KeyAction`, `TextKind`, `LifecycleKind`, `Modifiers`, `PointerEvent`, `KeyEvent`, `TextEvent`, `ResizeEvent`, `LifecycleEvent`, `Event`; normalizers (`pointer_moved`, `pointer_pressed`, `pointer_released`, `pointer_cancelled`, `pointer_wheel`, `key_down`, `key_repeat`, `key_up`, `text_commit`, `text_preedit`, `resize_event`, `lifecycle_event`); inspectors (`validate_event`, `event_name`, `event_describe`, `event_kind`, `event_kind_name`, `event_kind_from_name`, `event_is_*`, `*_payload`); name helpers (`pointer_button_name/from_name`, `pointer_action_name`, `key_action_name`, `text_kind_name`, `lifecycle_kind_name/from_name`); `modifiers_*`, `default_dpi`, `min_dpi`, `max_dpi` |
| `phase` | `Phase` (`Capture`, `Target`, `Bubble`) with `phase_name`, `phase_from_name`, `phase_rank`, `phase_eq`, `phase_is_capture/target/bubble`, `phase_copy` |
| `path` | `RoutePath` as a root-to-node path: `root_path`, `child_path`, `path_segments`, `path_depth`, `path_is_root`, `path_parent`, `path_slot`, `path_eq`, `path_has_prefix`, `path_is_descendant`, `path_precedes`, `path_prefix_of`, `path_key`, `parse_path`, `validate_path`, `path_copy`, `path_max_depth` |
| `route` | `RouteStep`, `route_plan`, `route_step_key`, `route_plan_key`; `Propagation` with `propagation_start/stop/cancel/is_active/default_prevented`; `Disposition` (`Pass`, `Stop`, `Cancel`, `StopCancel`) with `disposition_name/from_name/stops/cancels`; `Listener`, `Delivery`, `DispatchReport`, `dispatch`, `report_handled`, `report_delivery_count`, `report_listener_ids`, `report_describe`, `listener_problems` |

## Minimal example

```noctivue
import event
import path
import phase
import route

main():
    let root = path::root_path()
    let listeners = [
        route::Listener {
            id: "root",
            path: path::path_copy(root),
            phase: phase::Target,
            disposition: route::Pass,
        },
    ]
    let report = route::dispatch(event::pointer_moved(4, 5), root, listeners)
    println(route::report_describe(report))
```

`examples/minimal.nv` is a complete, running example that builds a three-level
widget path, registers capture/target/bubble listeners, cancels at the target,
stops while bubbling, and prints the plan and report:

    noct run examples/minimal.nv

Output:

```text
target: /0/1
plan: capture:/,capture:/0,target:/0/1,bubble:/0,bubble:/
event: pointer.pressed(12,34,primary)
delivered: capture:/#window.capture;capture:/0#panel.capture;target:/0/1#button.press;bubble:/0#panel.bubble
deliveries: 4
stopped: true
cancelled: true
completed: false
```

## Tests

    noct test

Seven files cover event normalization per family, phase ranking, path
construction and ordering, route planning, propagation/cancellation, invalid
inputs, and the package entry point.

## Direct dependencies

None. The package uses only core language features, so it can be published and
consumed without any other registry package. `path::RoutePath` deliberately
mirrors `gui_widget_core::identity::WidgetId` without importing it; see the
0.0.2 notes.

## Routing rules

- `route_plan(target)` is pure. For a target at depth *n* it yields *n* capture
  steps (root down to the parent), one target step, then *n* bubble steps
  (parent up to root). A root target has exactly one target step.
- `dispatch` delivers listeners in plan order and, within one step, in
  registration order. It has no global registry and no hidden state.
- `Stop` ends delivery immediately, including later listeners registered for the
  same step. `Cancel` marks the default action as prevented and keeps
  propagating. `StopCancel` does both; they are independent, so a cancelled
  event still bubbles and a stopped event keeps its default unless it was also
  cancelled.
- A listener is delivered only when both its path and phase match a step.
  Listeners that never match are simply not delivered; the report shows what
  happened.
- `DispatchReport.completed` is `true` when propagation was not stopped, and
  `report_handled` is `true` when at least one listener was delivered.

## Ownership and error behavior

- Events, paths, phases, and listeners are immutable values. Values that contain
  lists (`RoutePath`, `Event`, `Listener`, `RouteStep`) are move-only in native
  mode: passing one to a function borrows it, while putting it in a struct or
  list literal consumes it. `path_copy` and `phase_copy` rebuild a value when it
  is needed in two places. The router does this internally, so callers can keep
  using a target path after dispatching to it.
- Nothing is global or implicitly shared: listeners, propagation state, and the
  report are explicit values returned from explicit calls.
- Fallible operations return `Result<T, String>` with a specific message:
  negative child slots, over-depth paths, malformed path keys, negative or
  over-length prefix depths, unknown phase/disposition/button/lifecycle/event-kind
  names, empty keys or text, non-positive resize dimensions, and out-of-range DPI
  are errors, never silent no-ops.
- `validate_event` re-checks a normalized event (canonical `wheel_delta`, non-empty
  key/text, positive size, DPI range) and rejects a hand-built value instead of
  repairing it. `validate_path` rejects negative segments and over-depth paths.

## Limitations (0.0.1)

- No renderer, window handles, native event decoding, hit testing, or focus
  management. An adapter must produce `event::Event` values and choose the
  target path.
- One struct per event family: fields an action does not use carry canonical
  defaults (for example `wheel_delta` is `0` outside a wheel event), and
  `validate_event` enforces the canonical form. Separate per-action payloads
  would remove the defaults but multiply the types.
- The language has no closures, so a `Listener` carries a `Disposition` that
  models what a handler would do rather than a callable. An application maps
  listener ids to real handlers and dispatches itself, or uses the report to
  drive them.
- There is no capture-on-target exception and no `stopImmediatePropagation`
  distinction: `Stop` skips every later delivery, including same-step listeners.
  Listener priority is registration order only.
- Through the re-exported entry point, functions and types resolve
  (`entry::event::event_name`), but enum variants do not
  (`entry::phase::Capture`); import the module directly when a variant is needed
  in an expression or pattern. `tests/entry_test.nv` pins the working subset.
- `path` duplicates the identity model instead of depending on `gui_widget_core`.

## Roadmap to 0.0.2

- Add a checked bridge to `gui_widget_core::identity::WidgetId`
  (`path_from_widget_id`, `widget_id_from_path`) and declare
  `gui_widget_core: =0.0.1` as a registry dependency once that package is
  published; replace the duplicated path code instead of extending it.
- Invoke handlers directly if the language gains function values/closures, so
  `dispatch` can call callbacks instead of modelling dispositions as data.
- Hit-testing integration to choose the target path from pointer coordinates,
  and focus/keyboard integration with `gui_focus_management`.
- Event batching and a native adapter decoder for the platform GUI runtime.
