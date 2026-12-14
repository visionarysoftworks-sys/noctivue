# scope_guard

Explicit cleanup guards for a language without destructors. A `Guard` is a
plain value that records a named scope, the action that closes it, and whether
the action is still owed; running it is an explicit act. It is pure value data:
no I/O, no globals, no hidden state.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Scope Guard").

## Modules

| Module | Responsibility |
| --- | --- |
| `guard` | `Guard { label, action, active }`, `GuardRun { guard, executed, action }`; `guard`, `is_active`, `dismiss`, `run`, `run_guard`, `describe` |
| `batch` | `guard_count`, `active_count`, `run_all` (reverse order, LIFO) |
| `scope` | `GuardResult { value, guard }` and `with_guard(label, action, body)` |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports all four namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name
`scope_guard`):

```noctivue
import @scope_guard
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import guard
import batch
import scope
```

## Example

```noctivue
import guard
import scope

fn main():
    match guard::guard("db", "close connection"):
        Ok(acquired):
            println(guard::describe(acquired))
            let outcome = guard::run_guard(acquired)
            println("executed: {outcome.executed}")
            println(guard::describe(outcome.guard))
        Err(e):
            println(e)
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
guard "db" active: close connection
executed: true
guard "db" dismissed: close connection
body: opened file
after: guard "file" dismissed: close file
guards: 2, active: 2
ran: release inner
ran: release outer
```

## Semantics

- `Guard` is a value, not a handle: `{ label, action, active }`. Nothing is
  closed when a guard is dropped or goes out of scope - the action is data
  that the caller interprets.
- `guard(label, action)` returns `Result<Guard, String>` and rejects an empty
  label or an empty action; the error names the empty field. A valid guard
  starts active.
- `is_active(guard)` is true while the cleanup is still owed.
- `dismiss(guard)` disarms a guard without running it and is idempotent.
- `run_guard(guard)` (contract name `run`) performs the cleanup at most once:
  an active guard reports `executed: true` with its action text and comes back
  dismissed; a dismissed guard reports `executed: false` with an empty action
  and is returned unchanged. A second run is a no-op.
- `with_guard(label, action, body)` runs `body(label)` while the guard is
  active, then runs the guard. The body receives the label so its result can
  name the scope. The body always runs; an invalid label/action pair yields an
  inactive guard with the fields preserved for the report.
- `guard_count(guards)` counts every guard; `active_count(guards)` counts only
  the active ones.
- `run_all(guards)` executes active guards in **reverse list order (LIFO)** and
  returns the actions that ran, in execution order. Later guards usually
  depend on earlier ones, so they are released first. Inactive guards are
  skipped. The list is a snapshot: `run_all` cannot mark the originals as
  dismissed.
- `describe(guard)` renders `guard "label" active: action` or
  `guard "label" dismissed: action`.

## Tests

    noct test

`tests/guard_test.nv` covers construction and rejection, dismiss idempotence,
run-once semantics, and the stable description. `tests/batch_test.nv` covers
counting and LIFO order, including skipped guards and the empty list.
`tests/with_guard_test.nv` covers body/label passing, cleanup afterwards, and
invalid bookkeeping. `tests/smoke_test.nv` checks the package metadata surface.

## Ownership and error behavior

Every value is immutable data and every operation returns a fresh value; a
`Guard` owns only its two strings. Construction is the only fallible operation
and returns `Result<Guard, String>` with a specific message, never a silently
invalid guard. Running and dismissing are total and idempotent, so double
cleanup is safe.

## Limitations

- **No destructors.** This package cannot close anything automatically; a
  guard that is never run or dismissed simply does nothing. That is the
  language contract, not a bug.
- **`run` is shadowed by a built-in.** The toolchain ships a built-in
  `run(component)` (a no-op outside UI mode) and the interpreter dispatches
  that name before any user function, even a qualified one. `guard::run`
  therefore exists for contract completeness but cannot be called from
  Noctivue source; call `guard::run_guard` instead. `batch::run_all` and
  `scope::with_guard` use the callable name internally.
- **`run_all` returns actions, not updated guards.** List elements are values,
  so the caller's list is unchanged after the run; keep the `GuardRun.guard`
  values when updated state matters.
- **String bodies only.** `with_guard` is monomorphic (`(String) -> String`)
  because generics are not reliably monomorphised in this toolchain.
- **Native backend.** `run_all` builds its result with
  `list_append_builtin`, which the native backends do not implement yet
  (interpreter and typecheck only), so native builds of this package are
  blocked by that known gap.
