# gui_button

An accessible button state machine for the Noctivue GUI feature libraries:
enabled/disabled, focus, hover, press/release, activation, keyboard activation,
theme state keys, and an accessibility projection. It is deliberately
**renderer-free**: no drawing, window handles, pointer hit testing, or native
widgets live here.

Version `0.0.1` is pre-stability. It is built against `gui_widget_core`
`0.0.2`, `gui_event_routing` `0.0.1`, `gui_focus_management` `0.0.2`,
`gui_accessibility_tree` `0.0.2`, and `gui_theme_engine` `0.0.1`.

## Public surface

One `lib/main.nv` re-exports four namespaces:

| Namespace | What it provides |
| --- | --- |
| `button` | `ButtonState`, `ButtonEvent`, `button_state`, `with_enabled`, `with_focused`, `hover`, `press`, `release`, `activate_by_key`, `keyboard_press`, `keyboard_release`, `cancel`, `is_active`, `is_activation_key`, `describe`, `state_equal`, `button_event_state`, `button_event_name`, `button_event_is_activated` |
| `style` | `style_state`: `normal`, `hovered`, `pressed`, `focused`, or `disabled` for theme token lookup |
| `a11y` | `to_accessible_node`: role `RoleButton`, the accessible name, and the enabled/visible/focusable/focused/pressed states |
| `input` | `key_event`: normalized keyboard events to press/activate; `focus_event`: focus ring projection onto the button state |

`ButtonState` is plain data with five fields: `enabled`, `focused`, `hovered`,
`pressed`, and `activated_count`. `ButtonEvent` is `Activated(ButtonState)` or
`ReleasedOutside(ButtonState)`; both variants carry the resulting state, and
`button_event_state` extracts it.

## Minimal example

```noctivue
import button

fn expect_state(value: Result<button::ButtonState, String>) -> button::ButtonState:
    match value:
        Ok(found): found
        Err(e): panic("expected state: {e}")

main():
    var current = button::hover(button::button_state(), true)
    current = expect_state(button::press(current))
    match button::release(current):
        Ok(value):
            let next = button::button_event_state(value)
            let text = button::describe(next)
            println("activated: {text}")
        Err(e):
            panic("expected release: {e}")
```

`examples/minimal.nv` is a complete, compiling example that drives one button
through pointer and keyboard input, prints theme states, and builds an
accessible node:

    noct run examples/minimal.nv

Expected output:

```text
idle: enabled,activated=0 | theme=normal
pointer down: enabled,hovered,pressed,activated=0 | theme=pressed
pointer up: enabled,hovered,activated=1 | theme=hovered
key down: enabled,focused,hovered,pressed,activated=1 | theme=pressed
key up: enabled,focused,hovered,activated=2 | theme=focused
disabled: disabled,activated=2 | theme=disabled
a11y: name=Refresh states=[disabled,visible]
```

## Tests

    noct test

Seven contract files cover activation and release-outside, disabled rejection,
double press, keyboard activation, focus-ring requirements, theme state
precedence, the accessible node, and the package entry point.

## Direct dependencies

Registry packages, pinned exactly, tier native:

- `gui_widget_core =0.0.2` - `identity::WidgetId`, `composition::WidgetArena`.
- `gui_event_routing =0.0.1` - normalized `Event` and `key_payload`.
- `gui_focus_management =0.0.2` - `ring::FocusRing` and
  `transfer::focus_eligibility` for the focus projection.
- `gui_accessibility_tree =0.0.2` - `role::AccessibleRole`,
  `node::AccessibleStates`, and `node::AccessibleNode`.
- `gui_theme_engine =0.0.1` - the state-token suffix convention consumed by
  `style_state` (`resolve_state`).

No `path:` or `git:` dependencies are used. `nestpkg.lock` records the full
transitive closure (seven packages), so a fresh store can resolve every module
the suite imports.

## Ownership and error behavior

- Every value is immutable data. Every operation returns a new value; nothing
  is global or implicitly shared.
- Fallible operations return `Result<T, String>` with a specific message:
  pressing a disabled button, pressing twice, releasing without a press,
  focusing a disabled button, keyboard activation without focus, and
  unsupported activation keys are errors, never silent no-ops.
- Disabling clears focus, hover, and press; the activation count is preserved.
  Re-enabling starts idle.
- `release` activates only when the pointer is still over the button;
  otherwise it reports `ReleasedOutside` without incrementing the count.
- `key_event` presses on key-down, ignores repeats, and activates on key-up.
  A stray key-up is a no-op. Non-activation keys and non-keyboard events leave
  the state unchanged.
- `focus_event` blurs the button when the ring has no current entry, focuses it
  when the ring's current entry is eligible, and returns the focus rejection
  message when it is not.

## Limitations (0.0.1)

- No renderer, event loop, or native adapter. Pointer events are not routed
  here; callers drive `hover`/`press`/`release` from their own hit testing.
- `ButtonState` carries no widget id, so `focus_event` projects the ring's
  current entry onto the button instance the caller passes in. With several
  buttons, call it only for the one that owns the ring position.
- `style_state` returns a token suffix string; it does not resolve colors or
  lengths. Theme resolution stays in `gui_theme_engine`.
- Accessibility is a projection only: no announcements and no live-region
  updates.
- Toggle-button semantics (checked/expanded) are not modeled; `ButtonEvent`
  distinguishes activation from release-outside only.

## Compatibility notes

- `gui_theme_engine` is declared as a dependency because `style_state` emits
  its token suffix convention, but `style` deliberately does **not** import
  `gui_theme_engine::state::InteractionState`: Noctivue's flat import namespace
  would merge its `Pressed` variant with event-routing's
  `PointerAction::Pressed` and break the event module when both are linked.
  Callers that need the typed enum can map the string themselves.
- `gui_focus_management` and `gui_accessibility_tree` are pinned to the
  releases that depend on `gui_widget_core` `0.0.2`, so one closure has a single
  widget-core version.
