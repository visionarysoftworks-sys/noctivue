# assertions

Fail-loud assertion helpers for tests and contracts: every helper validates
its inputs and, on failure, panics with a labelled message carrying the
expected and the actual value - never a silent no-op.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.

Status: **implemented (0.0.1)**. Pure `.nv` with no dependencies beyond the
language core and this package's own modules. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## Layout

- `lib/messages.nv` - input validation (`text_problem`, `range_problem`) and
  `require_valid`.
- `lib/booleans.nv` - `assert_true`, `assert_false`, `assert_eq_bool`.
- `lib/integers.nv` - Int equality/inequality, range membership,
  `expect_eq_int`.
- `lib/strings.nv` - String equality/inequality, `assert_contains`, and the
  substring helper.
- `lib/options.nv` - `assert_some` / `assert_none` for `Option<Int>` and
  `Option<String>`.
- `lib/results.nv` - `assert_ok` / `assert_err` for `Result<Int, String>` and
  `Result<String, String>`.
- `lib/failure.nv` - unconditional `fail`.
- `lib/api.nv` - package name, priority, and the implemented capability list.
- `lib/main.nv` - barrel: re-exports every module.

## Public API

Import the barrel (`lib/main.nv`); every item is available flat, and the
module namespaces are re-exported too.

| Helper | Signature | Fails when |
| --- | --- | --- |
| `assert_true` | `(Bool, String) -> ()` | the value is false |
| `assert_false` | `(Bool, String) -> ()` | the value is true |
| `assert_eq_bool` | `(Bool, Bool, String) -> ()` | actual != expected |
| `assert_eq_int` / `assert_ne_int` | `(Int, Int, String) -> ()` | equal / not different |
| `assert_in_range` | `(Int, Int, Int) -> ()` | value outside `[minimum, maximum]` |
| `expect_eq_int` | `(Int, Int, String) -> Int` | actual != expected; returns actual |
| `assert_eq_string` / `assert_ne_string` | `(String, String, String) -> ()` | equal / not different |
| `assert_contains` | `(String, String) -> ()` | `part` is empty or absent from `text` |
| `assert_some_int` / `assert_none_int` | `(Option<Int>, String) -> ()` | wrong option shape |
| `assert_some_string` / `assert_none_string` | `(Option<String>, String) -> ()` | wrong option shape |
| `assert_ok_int` / `assert_err_int` | `(Result<Int, String>, String) -> ()` | wrong result shape |
| `assert_ok_string` / `assert_err_string` | `(Result<String, String>, String) -> ()` | wrong result shape |
| `fail` | `(String) -> ()` | always (it panics) |

Monomorphic `_int` / `_string` suffixes exist because Noctivue 0.0.1 does not
reliably monomorphise generic functions; `Option<T>` and `Result<T, E>` stay
the language types.

## Input validation

Arguments are validated **before** the condition is tested:

- a message or label must not be empty;
- an inclusive range must be ordered (`minimum <= maximum`);
- `assert_contains` rejects an empty `part`.

An invalid argument panics with its own message, e.g.

```
panic: assert_eq_int label must not be empty
panic: range is inverted: minimum 5 is greater than maximum 1
```

`text_problem(text, field)` and `range_problem(minimum, maximum)` return
`Option<String>` (`None` = valid) and are pure, so the rejected cases are
testable without aborting.

## Failure messages

A failing assertion panics with the helper name, the label, the expected and
the actual value:

```
panic: assert_eq_int failed: answer (expected 2, got 1)
panic: assert_none_int failed: absent (expected None, got Some(3))
panic: assert_ok_int failed: parse (expected Ok, got Err(boom))
panic: assert_contains failed: expected `z` inside `abc`
```

## Problem predicates

A panic cannot be caught in Noctivue 0.0.1, so each assertion also has a pure
`*_problem` predicate returning `Option<String>`: `None` means the assertion
holds, `Some(message)` is the exact text the assertion would panic with. This
is how the failure wording is covered by tests and how an example can show a
failing case without aborting. The predicates assume validated inputs.

## Usage

```noctivue
import assertions

fn main():
    assertions::assert_eq_int(2 + 2, 4, "arithmetic")
    assertions::assert_contains("noctivue", "tiv")
```

See `examples/minimal.nv` for a runnable tour:

    noct run examples/minimal.nv

Output:

```
passing assertions stayed quiet (kept 42)
would panic: assert_eq_int failed: answer (expected 2, got 1)
would panic: assert_contains failed: expected `z` inside `abc`
would panic: assert_none_int failed: absent (expected None, got Some(3))
invalid input: range is inverted: minimum 5 is greater than maximum 1
```

## Tests

    noct test

Seven suites cover the scaffold surface, input validation, Bool/Int
assertions, option assertions, result assertions, string/substring
assertions (including non-ASCII text), and the barrel.

## Limitations

- Noctivue 0.0.1 has no `never` type, so `fail` is declared unit-returning;
  `panic` does not return at runtime.
- A panic cannot be caught, so failing assertions are verified through the
  `*_problem` predicates and manual probes rather than in-process tests.
- `String.length` counts UTF-8 bytes while indexing is by Unicode scalar
  value; the substring helper counts characters explicitly, which is
  quadratic but correct for test-sized text.
