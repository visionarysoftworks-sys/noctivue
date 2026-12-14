# gui_touch_gestures

Normalized touch points and deterministic tap, long-press, pan, pinch, and
cancellation recognizers for the Noctivue GUI feature libraries. It is
deliberately **renderer-free**: no drawing, window handles, hit testing, or
native touch queue lives here. An adapter decodes platform contact input into
`point::TouchPoint` values; this package validates them, tracks them, and
recognizes gestures with an explicit state machine.

Version `0.0.1` is the first contract. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports seven namespaces:

| Namespace | What it provides |
| --- | --- |
| `point` | `TouchPoint`; `touch_point`, `moved_point`, `held_point`, `validate_point`; measurements `point_dx`, `point_dy`, `point_distance_squared`, `point_distance`, `point_duration_ms`, `points_distance_squared`, `points_start_distance_squared`, `coordinates_distance_squared`, `integer_sqrt`; `point_describe` |
| `phase` | `TouchPhase` (`TouchBegan`, `TouchMoved`, `TouchEnded`, `TouchCancelled`) with `phase_name`, `phase_from_name`, `phase_is_active`, `phase_is_terminal`, `phase_describe` |
| `config` | `GestureConfig`; `default_config`, `validate_config`, `gesture_config`, `config_describe` |
| `gesture` | `Gesture` (`GestureTap`, `GestureTapHold`, `GestureLongPress`, `GesturePan`, `GesturePinch`, `GestureCancelled`), `GestureEvent`; `gesture_event`, `tap_gesture`, `tap_hold_gesture`, `long_press_gesture`, `pan_gesture`, `pinch_gesture`, `cancelled_gesture`, `neutral_scale`; `gesture_name`, `gesture_from_name`, `gesture_event_name`, `gesture_event_describe` |
| `recognizer` | `Recognizer` (`points`, `config`, `state`, `start_ms`), `RecognizerResult`; `new_recognizer`, `new_default_recognizer`, `feed`, `tick`, `max_touch_points`, `describe`, `pinch_span`, `pinch_scale`, `recognizer_copy`, `recognizer_state_name`, `recognizer_point_count`, `recognizer_is_idle`, `recognizer_is_active` |
| `input` | Adapters from `gui_event_routing` pointer events: `pointer_is_touch_action`, `phase_from_pointer_action`, `phase_from_pointer_event`, `touch_begin`, `touch_update` |
| `target` | `GestureBinding`, `BindingUpdate`; `binding_for_widget`, `binding_for_target`, `binding_key`, `binding_feed`, `binding_describe`, `update_describe` |

## Minimal example

```noctivue
import gesture
import phase
import point
import recognizer

fn expect(value: Result<recognizer::RecognizerResult, String>) -> recognizer::RecognizerResult:
    match value:
        Ok(found): found
        Err(e): panic("expected feed: {e}")

main():
    let touched = recognizer::new_default_recognizer()
    let down = point::touch_point(0, 10, 10, 0)
    let began = expect(recognizer::feed(touched, down, phase::TouchBegan))
    let up = point::moved_point(down, 10, 10, 90)
    let ended = expect(recognizer::feed(began.recognizer, up, phase::TouchEnded))
    for event in ended.events:
        println(gesture::gesture_event_name(event))
```

`examples/minimal.nv` is a complete, running tour that taps, long-presses, pans
both planes, pinches, and cancels, printing every event:

    noct run examples/minimal.nv

Output:

```text
config: gesture_config(tap_max_distance=8,tap_max_ms=300,long_press_min_ms=500,pan_min_distance=10,pinch_min_delta=16)
tap: gesture_event(tap,at=12,11,delta=0,0,scale=1000,duration=120)
long_press: gesture_event(long_press,at=50,50,delta=0,0,scale=1000,duration=500)
pan_x: gesture_event(pan,at=15,0,delta=15,0,scale=1000,duration=20)
pan_y: gesture_event(pan,at=15,20,delta=0,20,scale=1000,duration=40)
pinch: gesture_event(pinch,at=65,0,delta=0,0,scale=1300,duration=20)
cancel: gesture_event(cancelled,at=5,5,delta=0,0,scale=1000,duration=50)
after_cancel: recognizer(state=idle,points=0,start_ms=0,config=gesture_config(tap_max_distance=8,tap_max_ms=300,long_press_min_ms=500,pan_min_distance=10,pinch_min_delta=16))
```

## Tests

    noct test

Eleven files cover point construction and measurement, configuration
validation, phase/gesture naming, tap/tap-hold/long-press, pan plane crossings,
pinch scale, cancellation, invalid inputs and time reversal, the event-routing
adapter, widget binding, and the package entry point.

## Direct dependencies

Registry packages only, declared in `nestpkg.nvpm`:

- `gui_widget_core =0.0.2` — `target` reduces a `WidgetId` to its canonical key.
- `gui_event_routing =0.0.1` — `input` adapts pointer events to touch phases and
  points.

Nothing depends on a source path or a git checkout.

## Recognition rules

- **Time is monotonic.** A point's current time never precedes its start, and a
  sample never precedes the latest tracked time. Backwards time is an error, not
  a clamp.
- **Tap** fires on release when travel is within `tap_max_distance` and the
  contact lasted at most `tap_max_ms`.
- **TapHold** fires on release when travel is within `tap_max_distance` but the
  contact outlived `tap_max_ms` without reaching `long_press_min_ms`.
- **LongPress** fires while the contact is still down (on a move or `tick`) once
  `long_press_min_ms` elapsed without leaving the tap slop, or on release when
  the threshold passed with no intermediate sample. It is emitted once.
- **Pan** fires once per plane: when `|dx|` reaches `pan_min_distance` the event
  carries `delta_x`, and when `|dy|` reaches it a second event carries
  `delta_y`. A diagonal jump produces x then y. Pan takes precedence over tap
  and long press. Travel past the tap slop but below the pan slop emits nothing
  on release.
- **Pinch** needs two contacts. When the span differs from the touch-down span
  by at least `pinch_min_delta`, one event carries the per-mille scale
  (`span * 1000 / baseline`). `pinch_scale` reports the live value afterwards.
- **Cancelled** is emitted for an explicit cancel phase, a third contact, or a
  zero pinch baseline. It always clears the recognizer.
- **Event order** within one sample is fixed: pan planes x then y, pinch
  measurements, then a terminal long-press/tap/tap-hold.
- **State labels** are `idle`, `pressed`, `long_press`, `pan_x`, `pan_y`,
  `pan_xy`, `pinch`, `pinching`, and `multi`. `multi` suppresses further events
  after one contact of a multi-touch gesture lifts, until every contact ends.

## Ownership and error behavior

- A `Recognizer` and a `RecognizerResult` contain lists, so they are move-only
  in native mode: `feed` consumes the recognizer and returns the advanced one.
  `recognizer_copy` rebuilds a recognizer when two places need it.
- `GestureEvent` contains an enum and is move-only; append it to a list or
  consume it immediately.
- Nothing is global or implicitly shared: thresholds, points, state, and events
  are explicit values returned from explicit calls. There is no clock: `tick`
  supplies time for holds.
- Fallible operations return `Result<T, String>` with a specific message:
  negative ids, negative times, time reversal, untracked ids on move/end,
  duplicate contact ids, invalid configurations, and ticks with zero or two
  contacts are errors, never silent no-ops.
- `validate_point` and `validate_config` re-check hand-built values instead of
  repairing them.

## Limitations (0.0.1)

- **Enum variant names are prefixed.** The language has one flat namespace per
  compilation, so two unit variants with the same name cannot coexist even in
  different enums or modules (a bare `Cancelled` resolves to whichever was
  defined last). `TouchPhase` therefore uses `TouchBegan`/`TouchMoved`/
  `TouchEnded`/`TouchCancelled` and `Gesture` uses `GestureTap`/…/
  `GestureCancelled`. Stable string names (`began`, `tap`, …) are unaffected and
  round-trip through `phase_from_name` / `gesture_from_name`. This is the same
  workaround as `PropertyValue`'s `TextValue`/`FlagValue` in `gui_widget_core`.
- **Pinch baseline is the touch-down span** between the two contacts' origins,
  not the span at the instant the second contact lands. Moving one contact
  before the second arrives shifts the baseline.
- **One pinch event per gesture.** After the threshold, the state becomes
  `pinching`; use `pinch_scale` for live values. The same field budget applies to
  pan (one event per plane).
- Scale arithmetic is integer per-mille and can overflow for coordinates near
  the `Int` limit; realistic logical-pixel spans are far below it.
- No swipe, fling, rotation, double-tap, or velocity estimation. No native
  adapter: `input` covers `gui_event_routing` pointer events only.
- Through the re-exported entry point, functions and types resolve
  (`entry::recognizer::feed`), but enum variants do not; import the module
  directly when a variant is needed in an expression or pattern.
