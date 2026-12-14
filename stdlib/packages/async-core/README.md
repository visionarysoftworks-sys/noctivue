# async_core

Async task values and a single-threaded executor model for Noctivue.

A `Task` is a record - identity, lifecycle state and result - and an
`Executor` is a list of tasks plus the next id to assign. **There is no real
scheduler here.** `poll` runs exactly one pending task by marking it done,
because in the value model a task's result is already known and there is no
future to drive. `Running` is the state a real adapter sets while a task
executes on a thread; the model accepts it and never produces it itself.
`sleep` consumes no time, `yield_now` yields nothing, and `block_on` completes
a task instead of blocking.

Priority: **P0 - Launch critical**. Domain: Concurrency, Async & Parallelism.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Async Core").

## Modules

| Module | Responsibility |
| --- | --- |
| `lib/tasks.nv` | `TaskState`, `Task`; state constructors and predicates, `task_state_name`, `state_from_name`, `task_state_rank`, `new_task`, `task_with`, `describe_task` |
| `lib/executor.nv` | `Executor`, `Spawned`, `PollOutcome`, `JoinOutcome`, `YieldPoint`; `new_executor`, `spawn_task`, `poll`, `poll_all`, `join`, `join_keep`, `await_task`, `cancel_task`, `block_on`, `yield_now`, `sleep`, `task_count`, `describe_executor` |
| `lib/api.nv` | package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |
| `lib/main.nv` | barrel (`export *`) |

## API

### Tasks (`tasks.nv`)

- `TaskState` - `Pending()`, `Running()`, `Done()`, `Cancelled()` (declared
  with parentheses, used bare).
- `Task { id: Int, state: TaskState, result: Int }`
- `pending()`, `running()`, `done()`, `cancelled()` - state values.
- `is_pending`, `is_running`, `is_done`, `is_cancelled_state`, `is_terminal`
- `task_state_name(state) -> String` - `"pending"`, `"running"`, `"done"`,
  `"cancelled"`.
- `state_from_name(name) -> TaskState` - the inverse; an unknown name maps to
  `Pending`.
- `task_state_rank(state) -> Int` - 0..3.
- `new_task(id, result) -> Task`, `task_with(id, state, result) -> Task`
- `describe_task(task) -> String` - `task 3: done (result 42)`.

### Executor (`executor.nv`)

- `Executor { tasks: [Task], next_id: Int }` - move-only (it contains a list).
- `Spawned { executor, id }`, `PollOutcome { executor, ran, id }`,
  `JoinOutcome { executor, result }`, `YieldPoint { ready }`
- `new_executor() -> Executor`
- `spawn_task(executor, result) -> Spawned` - queues a pending task. (`spawn`
  is a reserved keyword, hence the name.)
- `poll(executor) -> PollOutcome` - completes the first pending task.
  `ran` is false and `id` is `-1` when nothing is pending.
- `poll_all(executor) -> Executor` - polls until no pending task remains.
- `join(executor, id) -> Result<Int, String>` - the result of a done task;
  an error for a cancelled, pending, running or unknown task. Consumes the
  executor.
- `join_keep(executor, id) -> JoinOutcome` - the same, handing the executor
  back.
- `await_task(executor, id) -> Result<Int, String>` - polls until the task is
  terminal, then joins it. An unknown id is an error immediately.
- `cancel_task(executor, id) -> Result<Executor, String>` - cancels a pending
  or running task; cancelling a done task or an unknown id is an error.
  Cancelling twice succeeds.
- `block_on(task) -> Result<Int, String>` - the result of a done task; the
  value model completes a pending/running task immediately; a cancelled task
  is an error.
- `yield_now() -> YieldPoint`, `is_ready(point) -> Bool`
- `sleep(executor, duration_ticks) -> Executor` - no-op in the value model.
- `task_count(executor) -> Int`, `describe_executor(executor) -> String`

## Example

```nv
import executor
import tasks

fn main():
    let spawned = executor::spawn_task(executor::new_executor(), 42)
    let polled = executor::poll(spawned.executor)
    match executor::join(polled.executor, spawned.id):
        Ok(value): println("result: {value}")
        Err(e): println("join failed: {e}")
    match executor::block_on(tasks::new_task(1, 7)):
        Ok(value): println("blocked: {value}")
        Err(e): println("block_on failed: {e}")
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
spawned:     ids 0, 1, 2
polled:      task 0 (ran=true)
joined 0:    11
joined 1:    task 1 was cancelled
awaited 2:   33
block_on:    44
yield:       ready=true
sleep:       0 tasks after sleeping
```

## Semantics

- **No scheduler, no threads, no futures.** `poll` is a state transition, not
  a drive loop. Adapters own real execution and must preserve the state
  machine and results modeled here.
- **Executor is move-only.** It contains a list of tasks, so every operation
  takes it and returns it inside a result struct. Read-only accessors
  (`task_count`, `describe_executor`) are terminal reads: they consume the
  executor.
- **`Running` is for adapters.** The model never creates it, but `poll`
  preserves it and `cancel_task` can cancel it.
- **Cancellation keeps the result.** A cancelled task keeps its recorded
  result, but `join` refuses to deliver it.
- **`sleep` / `yield_now` model intent.** They record no time and schedule
  nothing; a real adapter implements them.

## Tests

    noct test

- `tests/tasks_test.nv` - state predicates, names, round-trip, ranks and task
  construction.
- `tests/executor_test.nv` - spawn ids, poll order, join rules, `poll_all`,
  cancellation, `await_task`, `block_on`, `yield_now` and `sleep`.
- `tests/barrel_test.nv` - the `main` barrel forwards both namespaces.
- `tests/smoke_test.nv` - package metadata surface.

## Limitations

- **No real async runtime**: no threads, no wakeups, no futures, no I/O
  readiness. This package models the semantics only.
- Tasks carry a single `Int` result; there is no generic `Task<T>`.
- `Executor` operations consume the executor because it is move-only; there
  is no borrowing in the language subset this package targets.
- `sleep` takes ticks, not a `Duration`; the value model has no clock.
