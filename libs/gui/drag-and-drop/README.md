# gui_drag_and_drop

Drag payload descriptors, drop targets, effect negotiation, and the
enter/over/leave/drop/cancel session state machine for the Noctivue GUI feature
libraries. It is deliberately **renderer-free and handle-free**: no drawing, hit
testing, native window, or event loop lives here. An adapter decides which
target is under the pointer, decodes platform input into `gui_event_routing`
events, and this package keeps the drag contract honest.

Version `0.0.1` is the first contract. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports six namespaces:

| Namespace | What it provides |
| --- | --- |
| `effect` | `DropEffect` (`Copy`, `Move`, `Link`, `None`); `effect_name`, `effect_from_name`, `effect_name_is_known`, `effect_rank`, `effect_from_rank`, `standard_effects`, `effect_is_available`, `effect_eq`, `effect_list_contains`, `available_effects`, `describe_effects` |
| `payload` | `DragPayload` (`kind`, `data`, `source`); `empty_payload`, `payload_is_empty`, `payload_kind_name`, `payload_source_name`, `payload_data_length`, `payload_kind_is_valid`, `make_payload`, `validate_payload`, `payload_describe` |
| `target` | `DragTarget` (`id`, `accepted_kinds`, `allowed_effects`, `disabled`); `make_target`, `validate_target`, `target_accepts`, `target_allows`, `target_describe`, `target_set_disabled` |
| `negotiate` | `DragCapabilities`; `drag_capabilities`, `standard_capabilities`, `copy_capabilities`, `capabilities_support`, `negotiate_effect`, `negotiate_for_capabilities`, `drag_capabilities_describe` |
| `session` | `DragSession`, `DropResult`; state names (`state_idle`, `state_dragging`, `state_over`, `state_dropped`, `state_cancelled`, `state_is_known`, `state_is_active`, `state_is_terminal`); `idle_session`, `session_has_effect`, `session_effect_text`, `validate_session`; transitions `start`, `start_from`, `enter_target`, `enter_target_with_capabilities`, `enter_target_with_effects`, `move_over`, `leave_target`, `finish_drop`, `drop`, `cancel`, `is_active`; presentation `describe`, `accessible_announcement`, `drop_result_describe`; pointer mapping `pointer_event` |
| `bridge` | `DragPoint`; `drag_point`, `drag_point_describe`, `target_id_from_widget`, `target_from_widget`, `point_in_window` |

## Minimal example

```noctivue
import effect
import payload
import session
import target

main():
    let content = payload::make_payload("text/plain", "hello", "editor")
    match content:
        Ok(valid):
            let canvas = target::make_target("canvas", ["text/plain"], [effect::Copy], false)
            match canvas:
                Ok(zone):
                    match session::start(valid, 10, 20):
                        Ok(started):
                            match session::enter_target(started, zone):
                                Ok(over): println(session::accessible_announcement(over))
                                Err(e): println("cannot enter: {e}")
                        Err(e): println("cannot start: {e}")
                Err(e): println("bad target: {e}")
        Err(e): println("bad payload: {e}")
```

`examples/minimal.nv` is a complete, running example that describes a payload
and target, starts a session, enters the target, announces it, moves the
pointer, drops it, refuses a targetless drop, and maps a pointer press / move /
cancel:

    noct run examples/minimal.nv

Output:

```text
payload: payload(kind=text/plain source=editor bytes=5)
target: target(canvas accepts=text/plain,image/png effects=move,copy disabled=false)
started: drag(dragging kind=text/plain source=editor at=10,20)
over: drag(over kind=text/plain target=canvas effect=copy at=10,20)
announce: Dragging text/plain over canvas; copy will be applied on drop.
dropped: canvas effect=copy
refused: drop requires a drag session over a target
pointer: drag(dragging kind=pointer source=pointer at=6,7)
pointer: drag(cancelled kind=pointer)
```

## Dependencies

Direct, registry-only dependencies (tier native; no `path:` or `git:` sources):

- `gui_widget_core: =0.0.2` - widget path keys become target ids and payload
  sources (`bridge::target_id_from_widget`, `target_from_widget`).
- `gui_event_routing: =0.0.1` - normalized pointer events drive
  `session::pointer_event`.
- `gui_window_management: =0.0.1` - physical pointer pixels become logical
  coordinates at a window's DPI (`bridge::point_in_window`).

## How a drag is modeled

- A **payload** is what is dragged: a MIME-like `kind`, inline `data`, and a
  `source` name. The kind is one token without whitespace; the data may be empty
  when the content lives elsewhere; the source must not be empty.
- A **target** is a capability descriptor, not a rectangle. It accepts a set of
  kinds, allows a set of effects, and can be disabled. Hit testing belongs to the
  adapter; a target "overlaps" a drag when the payload kind is in its accepted
  kinds, which is the capability overlap negotiated here.
- An **effect** is the action a drop performs: `Copy` beats `Move`, which beats
  `Link`. `enter_target` computes the first allowed intersection; a disabled
  target, an empty intersection, or a source capability set that lacks the
  effect negotiates no effect.
- A **session** is immutable and transitions explicitly:

  | State | Payload | Target | Effect |
  | --- | --- | --- | --- |
  | `idle` | empty placeholder | empty | absent |
  | `dragging` | valid | empty | absent |
  | `over` | valid | set | negotiated, may be absent |
  | `dropped` | valid | set | present |
  | `cancelled` | valid | empty | absent |

  `start` begins a drag, `enter_target` requires `dragging` and moves to `over`,
  `leave_target` returns to `dragging`, `finish_drop` / `drop` require an `over`
  session with a negotiated effect, and `cancel` ends an active session. Dropped
  and cancelled sessions are terminal; `cancel` is idempotent and never
  resurrects them.
- `pointer_event` maps a normalized `gui_event_routing` event: a press on an
  idle session starts a pointer drag (kind `pointer`, source `pointer`, data
  `x,y`), a move repositions it, a release drops it, and a cancel cancels it.
  Applications dragging real content call `start` with their payload first and
  route only moved/released/cancelled events through the mapping.

## The `None` effect and `Option`

`DropEffect` declares the contract's `None` variant, and `effect_name` maps it
to `none`. It **cannot be constructed in an expression** in Noctivue: the
prelude resolves the bare identifier `None` to `Option::None` before any user
enum is considered (see `docs/LANGUAGE_DISCOVERED_LIMITATIONS.md`). Absence is
therefore represented by `Option<DropEffect>` everywhere: `DragSession.effect`
is `Option<DropEffect>`, negotiation returns `Option<DropEffect>`, and
`drop` rejects an absent effect. `DropEffect::None` stays declared so matches
remain exhaustive and a future compiler fix needs no source change.

## Error and ownership behavior

- Every value is immutable. Transitions return a new `DragSession`; the original
  is untouched. Lists (accepted kinds, allowed effects) are ordinary values,
  normalized once by `make_target` and never mutated.
- Fallible operations return `Result<T, String>` with a specific message:
  invalid payloads, invalid targets, entering without a `dragging` session,
  rejecting the payload kind, dropping with no target or no negotiated effect,
  and non-pointer events are errors, never silent no-ops.
- `move_over` and `leave_target` are total: they update an active / over session
  and return anything else unchanged. `cancel` is total for the same reason.
- There is no hidden global state, no native resource, and therefore no
  teardown beyond dropping the value.
- `validate_payload`, `validate_target`, and `validate_session` re-check
  hand-built values and reject them instead of repairing them.

## Limitations (0.0.1)

- No renderer, hit testing, native event decoding, or actual content transfer.
  A drop reports `DropResult`; moving or copying the bytes is the application
  adapter's job.
- A target has no geometry: overlap is capability overlap. An adapter that
  wants a rectangle test does it before calling `enter_target`.
- Coordinates are logical integers; negative screen coordinates are accepted by
  the session, but `bridge::point_in_window` inherits the scale contract's
  non-negative rounding rule.
- `DragSession.effect` is `Option<DropEffect>` rather than `DropEffect`; see the
  `None` section above.
- `start(payload, x, y)` has no session to inspect, so the "reject while
  active" rule lives in `start_from(session, payload, x, y)`.
- Noctivue's flat import namespace merges enum variant names. `Copy` and `Move`
  are common words; a program linking several packages should qualify them.
- `pointer_event` invents a `pointer` payload on press because a pointer event
  carries no drag content. Real drags should call `start` first.

## Tests

    noct test

Nine suites cover effect names/ranks/equality, payload validation, target
normalization and refusal, effect negotiation order and capability
intersection, the full session transition table (including disabled targets,
targetless drops, and cancellation), pointer mapping, accessible announcements,
the widget/window bridges, and the re-exported entry point.
