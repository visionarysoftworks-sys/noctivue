# exit-status

Portable process exit status for Noctivue.

`ExitStatus` is the outcome of a finished process in portable form:
`Success` (exit code 0), `Failure(code)` (a non-zero exit code) or
`Signaled(signal)` (terminated by a signal). The package has no OS handle,
platform adapter or global state: every operation is a pure function of its
arguments.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## Layout

| Module | Contents |
| --- | --- |
| `lib/status.nv` | `ExitStatus`, constructors, predicates, `code`/`signal`, `equals` |
| `lib/rendering.nv` | stable `name` and human `describe` text |
| `lib/api.nv` | package metadata and the implemented capability list |
| `lib/main.nv` | barrel (`export *`) |

## API

### Values (`status.nv`)

- `ExitStatus` - `Success`, `Failure(Int)`, `Signaled(Int)`.
- `success() -> ExitStatus` - the successful status.
- `failure(code) -> Result<ExitStatus, String>` - a failure carrying a
  portable exit code. The code must be in `0..=255` (inclusive); anything
  else is an error. `failure(0)` is `Failure(0)`, which is distinct from
  `success()`.
- `signaled(signal) -> Result<ExitStatus, String>` - a signal-terminated
  status. The signal must be positive (zero means "no signal").
- `from_code(code) -> ExitStatus` - the conventional raw mapping: `0` is
  `Success`, anything else is `Failure(code)`. The code is kept exactly as
  given (no truncation or validation), so wide or negative platform codes
  survive for diagnostics; use `failure` when the portable range must be
  enforced. `from_code(0)` never yields `Failure(0)`.
- `code(status) -> Option<Int>` - `Some(0)` for `Success`, `Some(code)` for
  `Failure`, `None` for `Signaled` (a signal-terminated process has no exit
  code).
- `signal(status) -> Option<Int>` - the signal number for `Signaled`,
  `None` otherwise.
- `is_success(status) -> Bool`, `is_failure(status) -> Bool`,
  `is_signaled(status) -> Bool`.
- `equals(a, b) -> Bool` - structural equality (same variant and payload).
  Enums are move-only, so both values are consumed; build fresh values when a
  comparison must be repeated.

### Text (`rendering.nv`)

- `name(status) -> String` - machine-readable variant name: `success`,
  `failure` or `signaled`.
- `describe(status) -> String` - human sentence:
  - `Success` -> `success`
  - `Failure(code)` -> `failure with exit code {code}`
  - `Signaled(signal)` -> `terminated by signal {signal}`

Both spellings are stable and tested verbatim. Signal numbers are not
interpreted: `Signaled(9)` means the OS reported 9, not "SIGKILL".

## Example

```nv
import rendering
import status

fn main():
    let ok = status::success()
    let text = rendering::describe(ok)
    println("success: {text}")

    match status::failure(3):
        Ok(failed):
            let failed_text = rendering::describe(failed)
            println("failure(3): {failed_text}")
        Err(e):
            println("failure(3) rejected: {e}")

    let code = status::from_code(2)
    let code_text = rendering::describe(code)
    println("from_code(2): {code_text}")
```

The shipped example (`examples/minimal.nv`) additionally covers signals,
`code`/`signal` accessors, equality and constructor validation. Run it from
the package root:

    noct run examples/minimal.nv

Output:

    success: success
    failure(3): failure with exit code 3
    signaled(9): terminated by signal 9
    from_code(0): success
    from_code(2): failure with exit code 2
    names: success, failure, signaled
    success code: 0
    signaled code: none
    equals failure(3), failure(3): true
    equals failure(3), signaled(3): false
    failure(256): rejected (exit code must be between 0 and 255, got 256)
    signaled(0): rejected (signal number must be positive, got 0)

## Tests

    noct test

The suite covers constructor range validation (`0..=255`, positive signals),
the raw `from_code` mapping, `code`/`signal` accessors, predicates,
structural equality across variants and payloads, verbatim `name`/`describe`
text, barrel forwarding, and the declared capability list.
