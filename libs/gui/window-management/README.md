# gui_window_management

Platform-neutral window configuration, lifecycle, logical size, scale, and
capability contracts for the Noctivue GUI feature libraries. It is deliberately
**renderer-free and handle-free**: no native window, drawing surface, event
loop, or monitor enumeration lives here. A platform adapter owns those and feeds
normalized `gui_event_routing` events in.

Version `0.0.1` is the first contract. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports eight namespaces:

| Namespace | What it provides |
| --- | --- |
| `size` | `LogicalSize`, `SizeLimits`; positive-size validation, closed per-axis limits, `clamp_window_size`, `require_size_in_limits`, `size_describe`, `max_extent` |
| `scale` | DPI validation (`48..768`), `round_divide`, `scale_percent`, `scale_text`, `dpi_from_scale_percent`, `logical_to_physical`, `physical_to_logical`, `clamp_dpi`, `reference_dpi`; overflow-checked integer math |
| `hints` | Adapter hint bag over `gui_widget_core::properties`: `empty_hints`, `set_hint`, `merge_hints`, `hint_names`, `has_hint`, `find_hint`, typed reads, `describe_hints` |
| `config` | `WindowConfig` (title, logical size, limits, resizable, decorations, scale, hints); `default_config`, `validate_config`, `with_title/size/limits/resizable/decorations/scale/hint/hints`, `describe_config` |
| `lifecycle` | `WindowState` (`Created`, `Shown`, `Focused`, `Hidden`, `Closed`), `WindowAction` (`Show`, `Focus`, `Blur`, `Hide`, `Close`), `apply_action`, `can_apply`, `allowed_actions`, names and parsing, `is_alive`, `is_visible` |
| `capability` | `WindowCapability`, `WindowCapabilities`, `AdapterProfile`; `supports`, `require_capability`, `negotiate_config`, `effective_scale`, names and description |
| `event_map` | `WindowUpdate`; `action_for_lifecycle`, `apply_lifecycle_kind/event`, `apply_resize_event`, `apply_window_event` |
| `window` | `Window` aggregate: `window_open`, `window_show/focus/blur/hide/close`, `window_resize`, `window_set_scale`, `window_handle_event`, `window_is_open`, `describe_window` |

## Minimal example

```noctivue
import config
import window

main():
    let cfg = config::default_config("Demo")
    match window::window_open(cfg):
        Ok(opened):
            match window::window_show(opened):
                Ok(shown): println(window::describe_window(shown))
                Err(e): println("cannot show: {e}")
        Err(e): println("cannot open: {e}")
```

`examples/minimal.nv` is a complete, running example that builds a limited
144-DPI configuration with an adapter hint, negotiates capabilities, opens and
focuses the window, applies a physical-pixel resize event, and closes it:

    noct run examples/minimal.nv

Output:

```text
capabilities: resizable,decorations,high-dpi,multiple-windows,transparency,always-on-top,fullscreen,custom-title-bar
configured: Noctivue window 800x600 @144dpi resizable decorations hints:app-id
opened: focused Noctivue window 800x600 @144dpi resizable decorations hints:app-id
resized: focused Noctivue window 1067x600 @144dpi resizable decorations hints:app-id
scale: 150%
closed: closed Noctivue window 1067x600 @144dpi resizable decorations hints:app-id
still open: false
```

## Dependencies

Direct, registry-only dependencies (tier native; no `path:` or `git:` sources):

- `gui_widget_core: =0.0.2` - the adapter hint bag is a widget-core property list.
- `gui_event_routing: =0.0.1` - normalized resize/lifecycle events and the DPI range.

## Error and ownership behavior

- Every value is immutable. Setters return a new `WindowConfig`/`Window`; the
  original is untouched. Lists (hints) are ordinary values, copied on update.
- Fallible operations return `Result<T, String>` with a specific message:
  invalid sizes/limits, out-of-range DPI, illegal lifecycle transitions,
  unsupported capabilities, malformed or irrelevant events, and arithmetic
  overflow all fail explicitly.
- Clamping is only for a *valid* range: `with_size` and resize events clamp into
  the configured limits. A non-positive candidate, inverted limits, or a bad
  DPI is an error, never silently repaired.
- The lifecycle machine is strict: duplicate `show`/`focus`/`close` events are
  errors, and `Closed` is terminal. `can_apply` is a query over the same table.
- Capability negotiation refuses rather than downgrades: requesting decorations,
  resizing, or non-96 DPI from an adapter that did not report them is an error.
  `effective_scale` is the explicit query for what an adapter can honor.
- There is no hidden global state, no native resource, and therefore no
  teardown beyond dropping the value. An adapter that owns a native handle is
  responsible for destroying it when it observes the `Closed` state.

## Limitations

- No renderer, native window handle, event loop, or platform window creation:
  this is a contract package for adapters.
- Resize events are interpreted as **physical** pixels with a DPI; logical size
  is `round(physical * 96 / dpi)`. An adapter that reports logical pixels should
  not route them through `apply_resize_event`.
- DPI is an integer in `48..768` (the event-routing range); fractional scales
  are the rounded percentage, not an exact rational.
- Hint names and values are uninterpreted adapter data. The bag can set, merge,
  and read typed widget-core properties, but this package assigns no meaning to
  them.
- One window value at a time: no window list, z-order, monitor placement, or
  multi-window orchestration. `MultipleWindows` is only a reported capability.
- `WindowConfig` mirrors the native `gui::window::WindowConfig` fields but is an
  independent type; there is no automatic conversion.
- Noctivue's flat import namespace merges enum variants by name. `Closed` is
  shared with `gui::events::WindowEvent::Closed`; a program linking both should
  qualify or isolate the match.

## Tests

    noct test

Eight suites cover legal and illegal lifecycle transitions, size validation and
per-axis clamping, DPI bounds/rounding/overflow, hint ordering and merging,
configuration validation, capability refusal and negotiation, resize/lifecycle
event mapping, and the aggregate window.

## 0.0.2 notes

This package is `0.0.1`, built against `gui_widget_core@0.0.2` and
`gui_event_routing@0.0.1`. The 0.0.2 widget-core release added foundation
adapters and renamed `PropertyValue` variants (`TextValue`, `FlagValue`,
`NumberValue`, `IdentityValue`); the hint module uses only the current names.
No compatibility promises are made for the 0.0.1 surface: check the README and
tests before upgrading.
