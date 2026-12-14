---
title: Control flow
description: if, else, while, loop, for, break, and continue in Noctivue.
sidebar_position: 5
---

# Control flow

Noctivue's control flow is deliberately small: `if`/`else`, `while`, `loop`,
`for`, and `match`. Conditions are always `Bool`.

## `if` and `else`

```nv
main():
    let temperature = 18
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

:::warning Chained `else if` is not reliable yet
When an `else if` chain ends in a final `else`, both the matched branch and the
final `else` run today. Write the second test as an `if` nested inside `else`,
as above, until the [status page](/docs/reference/status) says otherwise.
:::

The condition must be a `Bool`. There is no truthiness:

```nv
// Not valid: Option<Int> is not Bool
if maybe_value:
    ...
```

Use `match` or `??` to turn an `Option` into a decision.

### Compact `if`

A single statement can sit on the same line as the condition:

```nv
main():
    let n = 5
    if n > 0: println("positive")
```

When the `else` is also short, it can share the line:

```nv
fn sign(n: Int) -> String:
    if n < 0: "negative" else: "non-negative"

main():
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

### `if` as a function result

At the end of a function, an `if`/`else` can produce the return value:

```nv
fn describe(n: Int) -> String:
    if n < 0:
        "negative"
    else:
        if n == 0:
            "zero"
        else:
            "positive"

main():
    println(describe(0))
    println(describe(-4))
```

Output:

```text
zero
negative
```

It is not an expression you can assign. This is **not** supported today:

```nv
// Not valid
let label = if x > 0: "positive" else: "non-positive"
```

Put the decision in a function that returns the value, or assign inside each
branch:

```nv
main():
    let x = 5
    var label = "non-positive"
    if x > 0:
        label = "positive"
    println(label)
```

Output:

```text
positive
```

## `while`

`while` repeats a block while its condition is `true`:

```nv
main():
    var n = 3
    while n > 0:
        println("{n}")
        n = n - 1
    println("liftoff")
```

Output:

```text
3
2
1
liftoff
```

:::warning Increment explicitly
Use `n = n - 1`, not `n -= 1`. Compound assignment is not usable in this build
and will not change `n` the way you expect.
:::

A compact `while` works for a single statement:

```nv
main():
    var i = 0
    while i < 3: i = i + 1
    println("{i}")
```

Output:

```text
3
```

## `loop`

`loop` repeats forever until a `break` leaves it:

```nv
main():
    var i = 0
    loop:
        i = i + 1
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
main():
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

Both work inside `while` and `loop` as well.

## `for`

`for` walks a list or a range:

```nv
main():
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

`for` currently requires an indented block or a braced block. A single inline
statement is not accepted:

```nv
// Not supported today
for n in 1..4: print("{n}")

// Write it this way
for n in 1..4:
    print("{n}")
```

## Matching values

`match` chooses an arm based on the shape of a value. It is a statement, and
each arm can be an inline expression or an indented block. The full treatment
lives in [Enums and matching](/docs/language/enums-and-match).

```nv
fn label(n: Int) -> String:
    match n:
        0: "zero"
        x if x < 0: "negative"
        _: "positive"

main():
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
