# gui_reactive_state

Explicit observable values, ordered subscriptions, deterministic update
notifications, batching, and unsubscribe/disposal for the Noctivue GUI feature
libraries. It is deliberately **renderer-free** and **global-state-free**: no
widgets, windows, event loop, or hidden identity counter live here.

Version `0.0.1` is the foundation. The public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports four namespaces:

| Namespace | What it provides |
| --- | --- |
| `value` | `StateValue` (`Text`, `Flag`, `Number`), constructors `text_value` / `flag_value` / `number_value`, `kind`, `summary`, `value_eq`, `as_text`, `as_flag`, `as_number`, and the move-aware `Transition` / `compare_values` |
| `subscription` | `Change` (observable id, version, old/new summaries), `change_eq`, `Subscriber`, `Subscription`, and the validated `subscription` token constructor |
| `observable` | `Observable`, `Notification`, `Update`: `create`, `observable_id`, `version`, `is_disposed`, `subscriber_count`, `subscriber_ids`, value accessors, `subscribe`, `unsubscribe`, `unsubscribe_id`, `set`, `unchanged`, `dispose` |
| `batch` | `Batch`, `begin`, `stage`, `staged_count`, `commit`, `rollback` |

## Minimal example

```noctivue
import observable
import subscription
import value

fn on_change(change: subscription::Change) -> String:
    "v{change.version}: {change.old_summary} -> {change.new_summary}"

fn main():
    match observable::create(1, value::text_value("idle")):
        Ok(o):
            match observable::subscribe(o, 10, on_change):
                Ok(listening):
                    match observable::set(listening, value::text_value("busy")):
                        Ok(update):
                            for note in update.notifications:
                                println("{note.subscriber_id}: {note.message}")
                        Err(e): println("set failed: {e}")
                Err(e): println("subscribe failed: {e}")
        Err(e): println("create failed: {e}")
```

`examples/minimal.nv` is a complete, compiling example covering subscribe,
change, batch, unsubscribe, and disposal:

    noct run examples/minimal.nv

## Tests

    noct test

The suite covers initial values, exactly one notification per subscriber per
change, no notification for an equal value, subscribe/unsubscribe, disposal,
deterministic multi-subscriber order, batching, and invalid inputs.

## Direct dependencies

None. The package uses only core language features, so it can be published and
consumed without any other registry package.

## Ownership and error behavior

- Every operation takes an `Observable` and returns a new one. Nothing is
  shared or globally registered; the caller chooses observable and subscriber
  ids, so two independently built graphs are identical.
- Notification order is subscription order, and every subscriber is called
  exactly once per real change. Equal values produce no change, no version
  bump, and no notification.
- `Change` contains only copyable data (ids, version, canonical summaries), so
  the same change can be delivered to every subscriber. `StateValue` itself is
  move-only; `value::compare_values` exists so setting a value can compare and
  keep it in one pass.
- Handlers observe: they return a short `String` label and cannot mutate the
  observable they were called from.
- Fallible operations return `Result<T, String>` with a specific message.
  Negative ids, duplicate subscriber ids, unknown unsubscribe ids, subscription
  tokens from another observable, and any operation on a disposed observable
  are errors, never silent no-ops.
- `dispose` clears every subscriber and is idempotent. Because values are
  copies, disposing one binding does not dispose another copy of the same
  observable; a batch holds its own snapshot.

## Limitations (0.0.1)

- `StateValue` is a concrete tagged value (text, flag, number), not a generic
  `Observable<T>`: 0.0.1 does not reliably monomorphise generic functions.
- There is no scheduling, async delivery, or coalescing outside `batch`; a
  handler runs synchronously inside `set`.
- No renderer or widget integration. `gui_data_binding` is expected to compose
  this package later.
- A batch coalesces to the latest staged value; it is not a replayable change
  log.
- Subscriber ids are unique per observable, not globally.

## Roadmap to 0.0.2

- `Observable<T>` and typed `Change<T>` once generic functions and structs are
  stable in the compiler.
- Derived/computed observables and selectors, built on the same explicit
  subscriber ordering.
- Integration notes for `gui_widget_core` and `gui_data_binding`, including
  property-bag bridging.
- Keep `compare_values`/`Transition` as the documented move-semantics escape
  hatch, or remove them if a `Clone`/`Copy` derivation becomes available.
