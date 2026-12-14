# contracts

Explicit preconditions, postconditions and invariants for design-by-contract
code, with a batch record for reporting violations and an explicit toggle for
production builds. Clauses return `Result<(), String>` instead of panicking, so
callers choose whether to propagate with `?`, collect, or abort.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Contracts").

## Modules

| Module | Responsibility |
| --- | --- |
| `contract` | `require`, `ensure`, `invariant`, the `*_enforced` variants, `satisfied`, `clause_message` |
| `checks` | `ContractCheck`; `check`, `check_enforced`, `require_check`, `ensure_check`, `invariant_check`, `check_all`, `all_passed`, `failure_report`, `describe`, `violation_of`, `count_passed`, `count_failed`, `enforced` |
| `snapshot` | `old_int`, `old_string`, `changed_int`, `unchanged_int`, `changed_string`, `unchanged_string`, and the `ensure_*` postcondition helpers |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports all four namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name `contracts`):

```noctivue
import @contracts
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import checks
import contract
import snapshot
```

## Example

```noctivue
import checks
import contract
import snapshot

fn safe_divide(numerator: Int, denominator: Int) -> Result<Int, String>:
    contract::require(denominator != 0, "denominator must not be zero")?
    let result = numerator / denominator
    contract::ensure(result * denominator == numerator, "division must be exact")?
    Ok(result)
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
10 / 2 = 5
error: precondition failed: denominator must not be zero
counter changed: true
all passed: false
1 contract failure
  [postcondition] result must be even
```

## Semantics

### Clauses

- `require(condition, message)` is a precondition: the caller must satisfy it
  before the call.
- `ensure(condition, message)` is a postcondition: the callee must establish
  it before returning.
- `invariant(condition, message)` must hold before and after an operation.
- A holding clause returns `Ok` with the unit value; a failing clause returns
  `Err("{kind} failed: {message}")`, or `Err("{kind} failed")` when the
  message is empty. The kinds are `precondition`, `postcondition` and
  `invariant`.
- `?` propagates a failure unchanged, so the clause kind survives to the
  caller.

### Enforcement toggle

The blueprint lists `set_enabled` / `is_enabled`, but Noctivue has no
module-level mutable state, so this package deliberately has no global
toggle. Instead, each `*_enforced` function takes an explicit flag:

```noctivue
contract::require_enforced(denominator != 0, "denominator != 0", enforce)
```

When `enforce` is false, the clause returns `Ok` and the condition's value is
ignored (the argument is still evaluated eagerly, as Noctivue has no lazy
arguments). A production build passes its own flag - a manifest setting, a
command-line value, or a parameter threaded from `main` - and tests pass
`true`. `contract::satisfied(condition, enforce)` and
`checks::enforced(condition, enforce)` expose the same policy as a plain
`Bool`. A disabled check built with `checks::check_enforced` is recorded as
**passed**, never as a failure the build chose not to enforce.

### Check batches

`ContractCheck { kind, message, passed }` is the data form of one evaluated
clause.

- `check(kind, passed, message)` builds a record; `require_check`,
  `ensure_check` and `invariant_check` fill in the standard kinds.
- `check_all(checks)` keeps only the failed records, in input order. Nothing
  is re-evaluated - every record already carries its outcome.
- `all_passed(checks)` is true when the batch is empty or every record passed.
- `failure_report(checks)` renders the failures deterministically, with no
  trailing newline:

  ```text
  2 contract failures
    [precondition] x must be positive
    [invariant] counter never negative
  ```

  The header is singular for exactly one failure, and the report is `""` when
  everything passed.
- `describe(check)` renders `PASS [kind] message` / `FAIL [kind] message`;
  `violation_of(check)` returns `None` or `Some("[kind] message")` for
  programmatic handling.
- `count_passed` / `count_failed` count the records without building a
  filtered list.

### Old-value snapshots

`old_int(value)` and `old_string(value)` capture a value at routine entry.
They are deliberately identity functions - they mark the capture point - and
the comparison helpers do the work:

```noctivue
let before = snapshot::old_int(balance)
let after = withdraw(balance, amount)
snapshot::ensure_unchanged_int(before - amount, after, "balance must drop by amount")?
```

`changed_int`, `unchanged_int`, `changed_string` and `unchanged_string` are
the pure predicates; `ensure_changed_int`, `ensure_unchanged_int`,
`ensure_changed_string` and `ensure_unchanged_string` wrap them as
postconditions returning the same `Result<(), String>` as `contract::ensure`.

## Tests

    noct test

`tests/contract_test.nv` covers every clause, message formatting, the
enforcement flag and the policy combinator.
`tests/checks_test.nv` covers record construction, batch filtering, counts,
the exact failure report, violation extraction and disabled-check recording.
`tests/snapshot_test.nv` covers old-value capture, change predicates and the
`ensure_*` postconditions. `tests/smoke_test.nv` checks the package metadata
surface.

## Ownership and error behavior

Clauses never panic and never terminate the process: a violation is an
`Err(String)` the caller owns and decides what to do with. `ContractCheck`
records are plain values; `check_all` returns a fresh list and leaves its input
untouched. Messages are free-form text and are embedded verbatim in the error,
so keep them short and specific.

## Limitations

- `()` is a type in Noctivue, not an expression: a clause returns `Ok` with a
  statement-only unit helper, and callers match `Ok(_)` rather than `Ok(())`.
- There is no global enable/disable; the flag is explicit as described above.
- A disabled clause still evaluates its condition and message arguments -
  Noctivue is eagerly evaluated - it only ignores the result.
- There is no closure-based `old` capture: `snapshot::old_*` is an explicit
  identity call you bind before the work.
- `check_all` returns the failures, not the full batch; keep the original list
  when the passing records are needed too.
