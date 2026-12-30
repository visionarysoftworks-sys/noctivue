---
title: Options and results
description: Represent absence with Option and failure with Result, including the ?? and ? operators.
sidebar_position: 10
---

# Options and results

Noctivue uses two states for the cases other languages handle with `null` and
exceptions:

- `Option[T]` — a value may be present (`Option.Some`) or absent (`Option.None`).
- `Result[T, E]` — an operation may succeed (`Result.Ok`) or fail (`Result.Err`).

Both use ordinary exhaustive `route` expressions.

## `Option`

```nv
derive find(index: Int) -> Option[Int]:
    if index < 3:
        Option.Some(value: index * 10)
    else:
        Option.None

shift main():
    println("{find(1) ?? -1}")
    println("{find(9) ?? -1}")
```

Output:

```text
10
-1
```

`??` is the lazy fallback operator: if the left side is `Option.Some(value)`,
it produces that value; if it is `Option.None`, it evaluates the right side.

Annotate when the compiler has nothing to infer from:

```nv
shift main():
    let maybe: Option[Int] <- Option.None
    println("{maybe ?? 0}")
```

Output:

```text
0
```

### Routing an `Option`

Use `route` when the two cases deserve different behavior:

```nv
derive find(index: Int) -> Option[Int]:
    if index < 3:
        Option.Some(value: index * 10)
    else:
        Option.None

shift main():
    let result: find(2)
    route result:
        Option.Some(value: value): println("found {value}")
        Option.None: println("nothing there")
```

Output:

```text
found 20
```

## `Result`

```nv
derive positive(n: Int) -> Result[Int, String]:
    if n > 0:
        Result.Ok(value: n)
    else:
        Result.Err(error: "not positive")

shift main():
    route positive(5):
        Result.Ok(value: value): println("ok {value}")
        Result.Err(error: message): println("error {message}")

    route positive(-1):
        Result.Ok(value: value): println("ok {value}")
        Result.Err(error: message): println("error {message}")
```

Output:

```text
ok 5
error not positive
```

The `Err` side carries a message. Here it is a `String`; the error type is part
of the `Result` type.

## Propagating errors with `?`

`?` unwraps a `Result.Ok` value and returns early from the function on
`Result.Err`:

```nv
derive positive(n: Int) -> Result[Int, String]:
    if n > 0:
        Result.Ok(value: n)
    else:
        Result.Err(error: "not positive")

shift doubled(n: Int) -> Result[Int, String]:
    let value: positive(n)?
    Result.Ok(value: value * 2)

shift main():
    route doubled(5):
        Result.Ok(value: value): println("ok {value}")
        Result.Err(error: message): println("error {message}")

    route doubled(-1):
        Result.Ok(value: value): println("ok {value}")
        Result.Err(error: message): println("error {message}")
```

Output:

```text
ok 10
error not positive
```

Use `?` inside a function that returns a `Result`. It passes the error to the
caller unchanged.

`?` also works on an `Option`: `Option.Some(value)` unwraps to `value`, and `Option.None`
returns early from the enclosing function with `None`. That function must
return `Option<T>`:

```nv
derive find(n: Int) -> Option[Int]:
    if n > 0:
        Option.Some(value: n)
    else:
        Option.None

derive doubled(n: Int) -> Option[Int]:
    let value: find(n)?
    Option.Some(value: value * 2)

shift main():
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
