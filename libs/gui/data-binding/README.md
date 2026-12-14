# gui_data_binding

Typed view-model bindings for the Noctivue GUI feature libraries: one-way,
two-way, and one-time updates, validation and error propagation, application to
widget properties, reactive observable sources, and explicit disposal.

It is deliberately **renderer-free**: no drawing, window handles, event loop, or
native widgets live here. A binding is plain data, so the same table can be
tested headlessly and consumed by any adapter.

Version `0.0.1` is pre-stability. The package is built against
`gui_reactive_state` `0.0.1` and `gui_widget_core` `0.0.2`.

## Public surface

One `lib/main.nv` re-exports four namespaces:

| Namespace | What it provides |
| --- | --- |
| `binding` | `BindingMode` (`OneWay`, `TwoWay`, `OneTime`), `mode_name`, `Binding`, `binding`, `validate_value`, `target_kind`, `parse_flag`, `parse_int` |
| `bindings` | `Bindings`, `empty_bindings`, `entry_count`, `next_binding_id`, `has_binding`, `binding_ids`, `bind`, `unbind`, `find`, `by_source`, `by_target`, `set_source`, `set_target`, `dispose_all`, `describe` |
| `properties` | `apply_to_properties`: project a table onto a `gui_widget_core` property bag |
| `sources` | `observable_source`: snapshot a binding as a `gui_reactive_state` observable |

## Semantics

- **One-way** moves source -> target on every update. **Two-way** moves
  source <-> target. **One-time** moves source -> target once: after its first
  non-empty value it is frozen and later source updates are ignored. A rejected
  first value leaves it waiting.
- A binding carries the last propagated `value`, a `valid` flag, and an `error`
  message. A fresh binding has no value and is invalid until one is propagated.
- `set_source` **records** validation failures: the entry keeps its last good
  value, sets `valid = false`, and stores the message. This lets a UI show the
  problem without losing the widget's last usable value.
- `set_target` is **strict and all-or-nothing**: it fails for an unknown
  target, a non-two-way entry, or a value that does not validate. Nothing is
  written when one matching entry is refused.
- Values are validated as non-empty and, for known typed targets, decoded:
  `enabled`, `visible`, `focusable`, `checked`, and `expanded` accept only
  `true`/`false`; `selected-index`, `minimum`, `maximum`, and `range-value`
  accept only decimal integers.
- `apply_to_properties` maps target names to `gui_widget_core::properties`
  keys. Unknown targets, and known typed targets whose text does not decode,
  become custom text properties under the target name. Invalid entries are
  skipped entirely. Table order decides: later entries win for one target.
- `observable_source` projects the value to `Text`, `Flag`, or `Number` from
  the target kind and creates an observable with a caller-chosen id. It is a
  **snapshot**, not a live subscription: update the observable or rebuild it
  when the model changes.
- Ids are allocated from `next_id` (starting at 1) and never reused: `unbind`
  and `dispose_all` keep the allocator. `bind` also refuses an id that a
  hand-built table already uses.

## Minimal example

```noctivue
import binding
import bindings

fn main():
    var form = bindings::empty_bindings()
    match bindings::bind(form, "user.name", "label", binding::OneWay):
        Ok(next): form = next
        Err(e): panic("bind failed: {e}")
    match bindings::set_source(form, "user.name", "Ada"):
        Ok(next): form = next
        Err(e): panic("update failed: {e}")
    println(bindings::describe(form))
```

`examples/minimal.nv` is a complete, compiling example covering all three
modes, validation state, property application, an observable snapshot, and
disposal:

    noct run examples/minimal.nv

Expected output:

```text
label: Ada
selected index: 36
placeholder: pro
bindings 3 next 4 | #1 one-way 'user.name' -> 'label' = "Ada" valid | #2 two-way 'user.age' -> 'selected-index' = "36" valid | #3 one-time 'user.plan' -> 'placeholder' = "pro" valid
bindings 3 next 4 | #1 one-way 'user.name' -> 'label' = "Ada" invalid: binding 1: target 'label' requires a non-empty value | #2 two-way 'user.age' -> 'selected-index' = "36" valid | #3 one-time 'user.plan' -> 'placeholder' = "pro" valid
observable 7: number:36
bindings 0 next 4
```

The second line shows the recorded error: the empty name did not overwrite
`Ada`, and the one-time plan stayed frozen at `pro`.

## Tests

    noct test

The suite covers binding construction and path validation, mode names, typed
validation, duplicate ids, unbind errors, unknown sources and targets,
one-way versus two-way updates, one-time freezing, last-good-value retention,
strict target writes, property application (typed, custom, fallback, ordering),
observable typing and snapshot isolation, disposal, and `describe`.

## Direct dependencies

Registry packages, pinned exactly: `gui_reactive_state =0.0.1` and
`gui_widget_core =0.0.2`. The lockfile carries their full transitive closure.
There are no path or git dependencies.

## Ownership and error behavior

- Every value is immutable data. Every operation returns a new table; nothing
  is global or implicitly shared.
- Fallible operations return `Result<T, String>` with a specific message.
  Structural problems (empty paths, duplicate ids, unknown ids or paths,
  non-two-way writes, invalid target values) are errors, never silent no-ops.
- Source-side validation failures are data, not errors: they are recorded on
  the entry so a caller can inspect and display them.
- `dispose_all` clears entries and keeps the allocator; an observable created
  from the table is independent and is disposed through `gui_reactive_state`.

## Limitations (0.0.1)

- Values are text. Typing is derived from the target name and decoded at the
  edge; there is no generic `Binding<T>` (0.0.1 does not reliably monomorphise
  generics).
- Empty values are invalid, so a binding cannot clear a widget property. Use a
  widget-side default or a custom property for that.
- The one-time freeze is marked by a non-empty propagated value; there is no
  separate frozen flag in the `Binding` record.
- Target names drive typing: a custom target that shares a known name is
  treated as that known kind.
- `parse_int` uses 64-bit `Int` arithmetic and does not detect overflow.
- Observables are snapshots; there is no automatic listener wiring from the
  table to an observable or back.
- No renderer, native adapter, async delivery, or persistence. The package is a
  platform-neutral model.
