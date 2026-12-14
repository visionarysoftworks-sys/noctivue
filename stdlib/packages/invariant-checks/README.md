# invariant_checks

Named invariants checked together: every failure is reported, not just the
first. An invariant is a name plus a boolean, a violation is a name plus a
reason, and the package turns a batch of invariants into a full list of
violations, a stable report, or a fail-fast error. It is pure value data - no
I/O, no globals, no hidden state.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Invariant Checks").

## Modules

| Module | Responsibility |
| --- | --- |
| `invariants` | `Invariant`; `invariant` constructor and single-value `check` |
| `violations` | `Violation` and its stable one-line form `line` |
| `checks` | `check_all`, `is_valid`, `violation_count` |
| `reporting` | `report` and `fail_fast` |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports all five namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name
`invariant_checks`):

```noctivue
import @invariant_checks
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import invariants
import violations
import checks
import reporting
```

## The records

```noctivue
Invariant {
    name: String,
    holds: Bool
}

Violation {
    name: String,
    message: String
}
```

Both are plain structs with public fields; a violation from `check` always
carries the invariant's name and the message `invariant does not hold`.

## Public API

| Item | Signature | Meaning |
| --- | --- | --- |
| `invariant` | `(String, Bool) -> Result<Invariant, String>` | Build a named invariant; rejects the empty name. |
| `check` | `(Invariant) -> Option<Violation>` | `None` while it holds, otherwise one violation. |
| `check_all` | `([Invariant]) -> [Violation]` | Check every invariant, keeping every violation in input order. |
| `is_valid` | `([Invariant]) -> Bool` | True when no invariant fails; an empty batch is valid. |
| `violation_count` | `([Invariant]) -> Int` | Number of failed invariants. |
| `report` | `([Invariant]) -> String` | One stable line per violation, `ok` when none. |
| `fail_fast` | `([Invariant]) -> Result<(), String>` | `Ok` when clean, otherwise the first violation in order. |
| `line` | `(Violation) -> String` | Stable single line: `name: message`. |

## Semantics

- Order is input order everywhere: `check_all`, `report` and `fail_fast` all
  see invariants, and therefore violations, in the order given.
- `report` returns exactly `ok` for a clean batch (including an empty one).
  Otherwise it joins `name: message` lines with `\n`, no trailing newline.
- `fail_fast` is a convenience over the same ordered list; it never hides a
  later violation from `check_all`/`report`, which always collect all of them.
- Names are opaque non-empty strings; whitespace is a valid name.

## Example

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
report:
ids unique: invariant does not hold
depth within limit: invariant does not hold
violations: 2
fail-fast: ids unique: invariant does not hold
```

## Tests

    noct test

Five suites cover construction and empty-name rejection, single-value
checking, batch collection and ordering, counting and validity, exact report
and fail-fast text with stability checks, the barrel surface, and the package
metadata smoke test.

## Limitations

- `check_all` grows its result with `list_append_builtin`, which native
  backends do not implement in this checkout; batch checking is
  interpreter/VM-only for now, like the rest of the stdlib collection
  helpers.
- `fail_fast` returns `Result<(), String>`. `()` is a type in this language,
  not an expression, so the success value comes from an internal
  statement-only helper.
- `Invariant.holds` is a snapshot boolean: there is no callback or lazy
  predicate, so a condition is evaluated where the invariant is built.
- `Violation.message` is fixed for a failed invariant; there is no custom
  message per invariant in this version.
