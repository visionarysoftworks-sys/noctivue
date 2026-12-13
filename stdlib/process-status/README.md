# process-status

The handle-free state of a child process: what the OS reported, validated
and rendered, with a strict lifecycle for updating it.

Status: **0.1.0**. Pure `.nv` with no dependencies beyond the language core
and this package's own internal modules. No OS handle, platform adapter, or
global state is involved.

## Why this package exists

`process-spawn` owns children and OS handles; `process-status` is the small
portable value those layers (and logs, UIs, supervisors) pass around
afterwards. Keeping it handle-free makes it copyable in spirit, testable
without spawning anything, and safe to store in a record of a finished run.

## Public API

Import the barrel (`lib/main.nv`); every item below is available flat, and
the module namespaces (`status`, `rendering`, `transition`, `api`) are
re-exported as well.

| Item | Signature | Meaning |
| --- | --- | --- |
| `ProcessStatus` | `Running() \| Exited(Int) \| Signaled(Int)` | The portable state of a child process. |
| `running` | `() -> ProcessStatus` | The initial state of an executing child. |
| `exited` | `(Int) -> Result<ProcessStatus, String>` | Finished with a non-negative exit code. |
| `signaled` | `(Int) -> Result<ProcessStatus, String>` | Terminated by a positive signal number. |
| `is_running` | `(ProcessStatus) -> Bool` | True only for `Running`. |
| `is_terminal` | `(ProcessStatus) -> Bool` | True for `Exited` and `Signaled`. |
| `code` | `(ProcessStatus) -> Option<Int>` | The exit code of `Exited`, else `None`. |
| `signal` | `(ProcessStatus) -> Option<Int>` | The signal of `Signaled`, else `None`. |
| `equals` | `(ProcessStatus, ProcessStatus) -> Bool` | Same variant and same payload. |
| `name` | `(ProcessStatus) -> String` | `running`, `exited` or `signaled`. |
| `describe` | `(ProcessStatus) -> String` | A human sentence (see below). |
| `transition` | `(ProcessStatus, ProcessStatus) -> Result<ProcessStatus, String>` | Validate and return the next state. |
| `package_name` / `package_priority` / `capabilities` / `capability_count` | metadata | The contract surface as data. |

## Construction rules

Constructors validate, so an existing `ProcessStatus` is always meaningful:

- **Exit codes are non-negative.** The value is kept exactly as given; it
  is not truncated to the POSIX 8-bit range, because Windows reports wide
  codes. A negative code is `Err`.
- **Signal numbers are positive.** Zero means "no signal", and negative
  numbers are not signals; both are `Err`.
- Platform signal numbering is not interpreted: `Signaled(9)` means the OS
  reported 9, not "SIGKILL" specifically.

## Text formats

`name` is stable and machine-readable; `describe` is for humans. Both are
tested verbatim:

| Status | `name` | `describe` |
| --- | --- | --- |
| `Running` | `running` | `running` |
| `Exited(0)` | `exited` | `exited with code 0` |
| `Exited(137)` | `exited` | `exited with code 137` |
| `Signaled(9)` | `signaled` | `terminated by signal 9` |

Exit code 0 gets no special wording: success is a policy decision for the
caller (see the `exit-status` package); this package only reports the state.

## Lifecycle

`transition(current, next)` enforces the whole graph:

```text
Running ──> Exited(code)
   └─────> Signaled(signal)
```

- `Running -> Exited` and `Running -> Signaled` return `Ok(next)`.
- `Running -> Running` is an `Err`: a running process can only become
  terminal.
- Any transition *out of* a terminal state is an `Err`, **including a
  terminal state to itself**: re-observing a finished process must not look
  like a state change.

The `Err` message names the offending state so a rejected update is
diagnosable.

## Ownership

Enums are move-only in this language, so a `ProcessStatus` is consumed by
the call that inspects it. Build a fresh value for each check (the tests and
example show the pattern), or keep the rendered `name` when a comparison
must be repeated.

## Usage

```noctivue
import process_status

fn main():
    match process_status::exited(0):
        Ok(done):
            println(process_status::describe(done))
        Err(e):
            println("bad status: {e}")
```

See `examples/minimal.nv` for a runnable tour:

    noct run examples/minimal.nv

## Tests

    noct test

Five suites cover construction/validation, predicates and accessors,
equality, the text formats, the lifecycle graph, and the barrel surface.

## Limitations

- No OS process is inspected: this is the status value, not a syscall
  wrapper. `process-spawn` produces these values from real children.
- No signal-name table (`SIGKILL` and friends): numbering is platform
  specific, so only the raw number is kept.
- No success/failure policy: see `exit-status` for that interpretation.
- Exit codes are not range-checked beyond non-negativity; the OS may
  truncate them when it reports them.
