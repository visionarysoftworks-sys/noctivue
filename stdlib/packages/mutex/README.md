# mutex

Modeled mutual exclusion for Noctivue.

`Mutex` is plain value data - `{ locked, poison, owner }` - and a `Guard` is
the proof that a holder may unlock it. `lock` never blocks: it acquires
immediately or returns `Err`. There is no wait queue, no fairness policy and no
thread in this package. A real adapter owns those concerns and must preserve
the rules modeled here:

- only one owner holds the mutex at a time;
- only the holder's guard can unlock it;
- a poisoned mutex refuses new locks until it is cleared.

Priority: **P0 - Launch critical**. Domain: Concurrency, Async & Parallelism.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Mutex").

## Modules

| Module | Responsibility |
| --- | --- |
| `lib/mutex.nv` | `Mutex`, `Locked`; `new_mutex`, `lock`, `try_lock`, `unlock`, `is_locked`, `is_poisoned`, `owner_of`, `poison`, `clear_poison`, `describe`, `lock_timeout_note` |
| `lib/guard.nv` | `Guard`; `guard`, `is_active`, `owner_of_guard`, `release`, `describe_guard` |
| `lib/api.nv` | package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |
| `lib/main.nv` | barrel (`export *`) |

## API

### The cell (`mutex.nv`)

- `Mutex { locked: Bool, poison: Bool, owner: Int }` - `owner` is `-1` while
  unlocked.
- `Locked { guard: Guard, mutex: Mutex }` - a successful acquisition.
- `new_mutex() -> Mutex` - unlocked and unpoisoned.
- `lock(cell, owner) -> Result<Locked, String>` - acquires for `owner`.
  Fails on a negative owner, a poisoned mutex, or an already locked mutex
  (reporting the current owner).
- `try_lock(cell, owner) -> Result<Locked, String>` - same rules, but the
  error for a held mutex says it does not wait.
- `unlock(cell, guard) -> Result<Mutex, String>` - fails when the guard is
  inactive, the mutex is not locked, or the guard's owner is not the current
  owner. Poison is preserved.
- `is_locked(cell) -> Bool`, `is_poisoned(cell) -> Bool`
- `owner_of(cell) -> Option<Int>` - `Some(owner)` while locked, `None`
  otherwise.
- `poison(cell) -> Mutex` - marks the mutex poisoned **and releases it**,
  modeling a holder that failed. Idempotent.
- `clear_poison(cell) -> Mutex` - clears the flag, keeping the lock state.
- `describe(cell) -> String` - `Mutex(unlocked)`, `Mutex(locked by 3)`,
  `Mutex(poisoned)` or `Mutex(poisoned, locked by 3)`.
- `lock_timeout_note() -> String` - why a timeout is an adapter concern.

### The proof (`guard.nv`)

- `Guard { owner: Int, active: Bool }`
- `guard(owner) -> Result<Guard, String>` - an active guard; negative owners
  are rejected (`-1` means "no owner").
- `is_active(held) -> Bool`
- `owner_of_guard(held) -> Int` - read it before `is_active`, which consumes
  the guard.
- `release(held) -> Guard` - deactivate explicitly. Idempotent.
- `describe_guard(held) -> String` - `Guard(owner 3, active)` or
  `Guard(owner 3, released)`.

## Example

```nv
import mutex

fn main():
    let cell = mutex::new_mutex()
    match mutex::lock(cell, 1):
        Ok(acquired):
            println(mutex::describe(acquired.mutex))
            match mutex::unlock(acquired.mutex, acquired.guard):
                Ok(released): println(mutex::describe(released))
                Err(e): println("unlock failed: {e}")
        Err(e):
            println("lock failed: {e}")
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
fresh:      Mutex(unlocked)
locked:     Mutex(locked by 1)
second:     refused (mutex is locked; try_lock does not wait)
released:   Mutex(unlocked)
poisoned:   Mutex(poisoned)
relock:     refused (mutex is poisoned; clear the poison before locking)
recovered:  Mutex(unlocked)
timeout:    lock_timeout is an adapter concern: the value model never waits
```

## Semantics

- **No blocking.** A held mutex is an error, not a wait. Adapters add queues,
  fairness and timeouts; the value model does not pretend to have them.
- **Explicit release.** Noctivue has no destructors, so a guard never unlocks
  implicitly. Dropping it leaves the mutex locked - visible in the value.
- **Poison is sticky.** `poison` releases the lock and marks the cell. Later
  acquisitions fail until `clear_poison`, which is the conscious "I accept the
  state" step.
- **Ownership is checked.** `unlock` compares the guard's owner with the
  mutex's owner; a foreign guard is an error.

## Tests

    noct test

- `tests/mutex_test.nv` - the full lifecycle: lock, double-lock rejection,
  foreign-guard rejection, unlock, poison, refusal, recovery.
- `tests/guard_test.nv` - guard validation, lifecycle and description.
- `tests/barrel_test.nv` - the `main` barrel forwards both namespaces.
- `tests/smoke_test.nv` - package metadata surface.

## Limitations

- This package does **not** provide a real OS lock or cross-thread mutual
  exclusion. It is a semantics model; adapters map it onto a runtime lock.
- `lock_timeout` is documented, not implemented: a timeout needs a scheduler
  to wait on (see `lock_timeout_note`).
- There is no reentrant lock, read-write lock, or condition variable.
