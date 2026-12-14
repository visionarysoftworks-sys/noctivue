# deferred_action

A LIFO queue of deferred actions: push work onto it while a scope is open,
then run it all at one explicit point (typically as a scope unwinds), newest
first. It is pure value data - no I/O, no globals, no hidden state - so the
caller decides when the deferred work happens.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Deferred Action").

## Modules

| Module | Responsibility |
| --- | --- |
| `queue` | `Action`, `Deferred`; `empty`, `push`, `pending`, `is_empty`, `peek`, `labels`, `cancel`, `describe` |
| `run` | `DeferredRun` and `run_all` (drain newest first) |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports all three namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name
`deferred_action`):

```noctivue
import @deferred_action
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import queue
import run
```

## Example

```noctivue
import queue
import run

fn main():
    var deferred = queue::empty()
    match queue::push(deferred, "close-file", "closed report.txt"):
        Ok(next):
            deferred = next
        Err(e):
            println(e)
    let outcome = run::run_all(deferred)
    for result in outcome.results:
        println(result)
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
Deferred(3 pending: release-lock, flush-log, close-file)
next: release-lock
Deferred(2 pending: release-lock, close-file)
ran: lock released
ran: closed report.txt
Deferred(0 pending)
```

## Semantics

- `Deferred.actions` is stored oldest first; the last element is the newest
  action and the next one to run. `labels`, `peek` and `run_all` all work
  from the end, so they report LIFO order.
- `push(deferred, label, payload)` appends an action and rejects an empty
  `label`; `payload` is free-form and may be empty. Labels need not be
  unique.
- `pending` is the action count; `is_empty` is `pending == 0`.
- `peek` returns the newest action (`Option<Action>`), or `None`.
- `labels` returns every label newest first.
- `cancel(deferred, label)` removes the **newest** action carrying `label`
  and errors when the label is empty or absent. Older duplicates stay
  queued; cancel again to remove them one at a time.
- `run_all(deferred)` drains the queue newest first. An action has no
  executable body in this value model: its `payload` is the recorded
  work/result, so each result is that action's payload, in execution order.
  The returned `DeferredRun { results, deferred }` pairs the results with
  the now-empty queue.
- `describe` renders `"Deferred(<n> pending: <newest>, ..., <oldest>)"`,
  or `"Deferred(0 pending)"` when empty.
- Every operation returns a fresh value; nothing mutates its input.

## Tests

    noct test

`tests/queue_test.nv` covers construction, push validation, LIFO labels and
peek; `tests/cancel_test.nv` covers removal, duplicate labels and error
messages; `tests/run_test.nv` covers LIFO results and draining;
`tests/describe_test.nv` pins the summary format; `tests/smoke_test.nv`
checks the package metadata surface.

## Ownership and error behavior

`Deferred` contains a list, so it is a managed value: operations take it by
value and return a fresh one. Fallible operations (`push`, `cancel`) return
`Result<T, String>` with a specific message - an empty label or a missing
label is an error, never a silent no-op.

## Limitations

- Actions are data, not closures: `payload` is a `String` and `run_all`
  cannot execute code. A host that wants real effects interprets the
  returned payloads after draining.
- There is no priority ordering: the queue is strictly LIFO.
- `cancel` removes one action per call; there is no `cancel_all(label)`.
- There is no `const`: shared values are function accessors, as `api.nv`
  shows.
