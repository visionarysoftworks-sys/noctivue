---
title: Control flow
description: if, else, while, loop, for, break, and continue in Noctivue.
sidebar_position: 5
---

# Control flow

Noctivue's control flow is deliberately small: `if`/`else`, `while`, `loop`,
`for`, and value-producing `route`. Conditions are always `Bool`.

## `if` and `else`

```nv
shift main():
    let temperature: 18
    if temperature < 15:
        println("cold")
    else:
        if temperature < 22:
            println("mild")
        else:
            println("warm")
```

Output:

```text
mild
```

Conditions are checked from top to bottom; only the first matching branch runs,
and the final `else` runs only when none of them match.

The condition must be a `Bool`. There is no truthiness:

```nv
// Not valid: Option<Int> is not Bool
if maybe_value:
    ...
```

Use `route` or `??` to turn an `Option` into a decision.

### Compact `if`

A single statement can sit on the same line as the condition:

```nv
shift main():
    let n: 5
    if n > 0: println("positive")
```

When the `else` is also short, it can share the line:

```nv
derive sign(n: Int) -> String:
    if n < 0: "negative" else: "non-negative"

shift main():
    println(sign(-2))
    println(sign(4))
```

Output:

```text
negative
non-negative
```

Use compact `if` for guards and one-line decisions. Expand it as soon as either
branch needs more than one statement.

:::note Conditions ending in a bare name
An inline body after a condition that ends in a name can be misread as call
sugar: `if n < limit: return "small"` is rejected in this build. Wrap the
condition in parentheses (`if (n < limit): return "small"`) or use an
indented body. Conditions ending in a literal, like `if n > 0: println(...)`,
work directly.
:::

### `if` as a function result

At the end of a function, an `if`/`else` can produce the return value:

```nv
derive describe(n: Int) -> String:
    if n < 0:
        "negative"
    else:
        if n == 0:
            "zero"
        else:
            "positive"

shift main():
    println(describe(0))
    println(describe(-4))
```

Output:

```text
zero
negative
```

An `if` expression can also be used to initialize a value:

```nv
let label: if x > 0: "positive" else: "non-positive"
```

Both branches must produce compatible values.

```nv
shift main():
    let x: 5
    let label: if x > 0: "positive" else: "non-positive"
    println(label)
```

Output:

```text
positive
```

## `while`

`while` repeats a block while its condition is `true`:

```nv
shift main():
    var n: 3
    while n > 0:
        println("{n}")
        n: n - 1
    println("liftoff")
```

Output:

```text
3
2
1
liftoff
```

A compact `while` works for a single statement (wrap a condition that ends in a
name in parentheses):

```nv
shift main():
    var i: 0
    while i < 3: i: i + 1
    println("{i}")
```

Output:

```text
3
```

## `loop`

`loop` repeats forever until a `break` leaves it:

```nv
shift main():
    var i: 0
    loop:
        i: i + 1
        if i == 3:
            break
    println("{i}")
```

Output:

```text
3
```

Use `loop` when the exit condition belongs in the middle of the body, not at the
top. Otherwise `while` is clearer.

## `break` and `continue`

- `break` leaves the nearest loop.
- `continue` skips to the next iteration.

```nv
shift main():
    for n in 1..6:
        if n == 2:
            continue
        if n == 5:
            break
        println("{n}")
```

Output:

```text
1
3
4
```

Both work inside `while` and `loop` as well. Deferred statements (`defer`) also
run when `break` or `continue` leaves the current scope; see
[Statics, constants, and defer](/docs/language/statics-and-defer).

## `for`

`for` walks a list or a range:

```nv
shift main():
    for n in 1..4:
        print("{n}")
    println("")
    for name in ["Ada", "Grace", "Linus"]:
        println("hello, {name}")
```

Output:

```text
123
hello, Ada
hello, Grace
hello, Linus
```

The range `1..4` is exclusive; `1..=3` includes the end.

`for` also accepts a single inline statement after the colon when the iterable
is a range or a list literal:

```nv
shift main():
    for n in 1..4: print("{n}")
    println("")
```

Output:

```text
123
```

With a variable iterable (`for item in items: print(item)`), the inline form is
rejected today; use an indented or braced block for more than one statement, or
when iterating a variable.

## Routing values

`route` chooses the first row whose pattern fits and produces its result. The
route must be exhaustive or end with `otherwise`. The full treatment lives in
[States and routes](/docs/language/enums-and-match).

```nv
derive label(n: Int) -> String:
    route n:
        0: "zero"
        x if x < 0: "negative"
        otherwise: "positive"

shift main():
    println(label(0))
    println(label(-9))
    println(label(7))
```

Output:

```text
zero
negative
positive
```

## Next

Work with groups of values in [collections](/docs/language/collections).
