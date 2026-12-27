---
title: Options and results
description: Represent absence with Option and failure with Result, including the ?? and ? operators.
sidebar_position: 10
---

# Options and results

Noctivue uses two enums for the cases other languages handle with `null` and
exceptions:

- `Option<T>` — a value may be present (`Some`) or absent (`None`).
- `Result<T, E>` — an operation may succeed (`Ok`) or fail (`Err`).

Both are ordinary enums, so `match` works on them.

## `Option`

```nv
fn find(index: Int) -> Option<Int>:
    if index < 3:
        Some(index * 10)
    else:
        None

main():
    println("{find(1) ?? -1}")
    println("{find(9) ?? -1}")
```

Output:

```text
10
-1
```

`??` is the fallback operator: if the left side is `Some(value)`, it produces
`value`; if it is `None`, it produces the right side.

Annotate when the compiler has nothing to infer from:

```nv
main():
    let maybe: Option<Int> = None
    println("{maybe ?? 0}")
```

Output:

```text
0
```

### Matching an `Option`

Use `match` when the two cases deserve different behavior:

```nv
fn find(index: Int) -> Option<Int>:
    if index < 3:
        Some(index * 10)
    else:
        None

main():
    let result = find(2)
    match result:
        Some(value): println("found {value}")
        None: println("nothing there")
```

Output:

```text
found 20
```

### No `if let` yet

Other languages let you write `if let Some(value) = maybe:`. Noctivue does not
support that today; the condition must be `Bool`. Use `match` or `??` instead.
The [gaps page](/docs/reference/gaps) records this limit.

## `Result`

```nv
fn positive(n: Int) -> Result<Int, String>:
    if n > 0:
        Ok(n)
    else:
        Err("not positive")

main():
    match positive(5):
        Ok(value): println("ok {value}")
        Err(message): println("error {message}")

    match positive(-1):
        Ok(value): println("ok {value}")
        Err(message): println("error {message}")
```

Output:

```text
ok 5
error not positive
```

The `Err` side carries a message. Here it is a `String`; the error type is part
of the `Result` type.

## Propagating errors with `?`

`?` unwraps an `Ok` value and returns early from the function on `Err`:

```nv
fn positive(n: Int) -> Result<Int, String>:
    if n > 0:
        Ok(n)
    else:
        Err("not positive")

fn doubled(n: Int) -> Result<Int, String>:
    let value = positive(n)?
    Ok(value * 2)

main():
    match doubled(5):
        Ok(value): println("ok {value}")
        Err(message): println("error {message}")

    match doubled(-1):
        Ok(value): println("ok {value}")
        Err(message): println("error {message}")
```

Output:

```text
ok 10
error not positive
```

Use `?` inside a function that returns a `Result`. It passes the error to the
caller unchanged.

`?` also works on an `Option`: `Some(value)` unwraps to `value`, and `None`
returns early from the enclosing function with `None`. That function must
return `Option<T>`:

```nv
fn find(n: Int) -> Option<Int>:
    if n > 0:
        Some(n)
    else:
        None

fn doubled(n: Int) -> Option<Int>:
    let value = find(n)?
    Some(value * 2)

main():
    println("{doubled(3) ?? -1} {doubled(-1) ?? -1}")
```

Output:

```text
6 -1
```

## When to use which

| Situation | Type |
|---|---|
| A lookup may find nothing | `Option<T>` |
| A value is optional | `Option<T>` |
| Parsing or validating input may fail | `Result<T, E>` |
| A function has a meaningful error message | `Result<T, E>` |
| You are unsure | `Option<T>` first; upgrade to `Result` when you need a reason |

## Next

Split programs across files with [modules](/docs/language/modules).
