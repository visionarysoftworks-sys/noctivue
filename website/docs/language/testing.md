---
title: Testing
description: Write assertions, run the test suite, and read the results.
sidebar_position: 12
---

# Testing

Noctivue tests are ordinary programs that use `assert`. A failed assertion stops
the run and reports the message.

## `assert`

`assert(condition, message)` checks that `condition` is `true`:

```nv
derive add(a: Int, b: Int) -> Int:
    a + b

shift main():
    assert(add(2, 3) == 5, "adds small numbers")
    assert(add(-2, 2) == 0, "adds to zero")
    assert(add(0, 0) == 0, "adds zeros")
    println("all checks passed")
```

Output:

```text
all checks passed
```

If an assertion fails, the program stops:

```nv
shift main(): assert(1 == 2, "one is not two")
```

```text
┌─ NOCTIVUE INSPECTION DOCKET E1002 ───────────────────────────┐
│ ITEM      <no source location>                               │
│ FAULT     panic: one is not two                              │
│ STATUS    [ REWORK REQUIRED ]                                │
└──────────────────────────────────────────────────────────────┘

SUMMARY  1 fault · 1 error, 0 warnings, 0 info
```

Write the message for the person who will see the failure. "one is not two" is
better than "assertion failed".

## A test file

`noct create` gives every project a `tests/main_test.nv`:

```nv
## Smoke test for hello_app (run: noct run tests/main_test.nv or noct test).

derive double(x: Int) -> Int:
    x * 2

shift main():
    assert(double(21) == 42, "double works")
    println("tests ok")
```

Run just that file:

```bash
noct run tests/main_test.nv
```

```text
tests ok
```

Or run the whole suite:

```bash
noct test
```

```text
tests ok
PASS  tests\main_test.nv

1 passed, 0 failed, 0 skipped
```

`noct test` runs each test file under `tests/` and prints one line per file plus
a summary.

## Structure of a test

Test files use the same language as the rest of the program:

```nv
## Tests for the basket total.

archetype Item:
    name: String
    price: Int

derive total_of(items: [Item]) -> Int:
    var total: 0
    for item in items:
        total: total + item.price
    total

shift main():
    let empty: [Item] <- []
    assert(total_of(empty) == 0, "empty basket is zero")

    let one: [Item(name: "tea", price: 3)]
    assert(total_of(one) == 3, "single item")

    let two: [
        Item(name: "tea", price: 3),
        Item(name: "cake", price: 5)
    ]
    assert(total_of(two) == 8, "two items")
    println("basket tests passed")
```

Output:

```text
basket tests passed
```

Helpers are plain functions. There is no separate test framework to learn yet:
put setup and checks in `main`, or call helper functions from it.

## A practical checklist

- Test the empty case.
- Test one item.
- Test the case that used to be a bug.
- Keep each assertion focused, with a message that names the expectation.
- Use `println` at the end so a passing run is visible in the terminal.

## Next

Read the [syntax cheat sheet](/docs/reference/syntax), or build the guided
[program that grows](/docs/guides/program-that-grows).
