---
title: Functions
description: Declare, call, and return values from functions in Noctivue.
sidebar_position: 4
---

# Functions

A function groups a computation under a name. `derive` declares a pure
computation; `shift` declares one that may perform effects. Both use typed
parameters and an optional return type.

```nv
derive double(n: Int) -> Int:
    n * 2

shift main():
    println("{double(21)}")
```

Output:

```text
42
```

## Choose the function role

Use `derive` for calculations that do not perform observable effects and
`shift` for I/O or other effects:

```nv
derive square(n: Int) -> Int: n * n

shift announce(message: String):
    println(message)
```

`derive` cannot perform effects or call `shift`; `shift` may call either role.

## Returning a value

The last expression in the body is the return value:

```nv
derive greeting(name: String) -> String:
    "Hello, {name}!"

shift main():
    println(greeting("Ada"))
```

Output:

```text
Hello, Ada!
```

You can also return early with `return`. This is useful for guards:

```nv
derive sign(n: Int) -> String:
    if n > 0:
        return "positive"
    if n < 0:
        return "negative"
    return "zero"

shift main():
    println(sign(3))
    println(sign(-3))
    println(sign(0))
```

Output:

```text
positive
negative
zero
```

## Functions without a return type

If you omit `-> Type`, the function returns nothing (`Unit`). Use it for
actions:

```nv
shift announce(message: String):
    println(message)

shift main():
    announce("Ready.")
```

Output:

```text
Ready.
```

## Parameters

Each parameter needs a name and a type:

```nv
derive rectangle_area(width: Int, height: Int) -> Int:
    width * height

shift main():
    println("{rectangle_area(3, 4)}")
```

Output:

```text
12
```

Parameter types are required. Write `derive add(a: Int, b: Int) -> Int:`.

### Named arguments

Calls may name their arguments. This is most useful when two parameters have
the same type and position is easy to mix up:

```nv
derive rectangle_area(width: Int, height: Int) -> Int:
    width * height

shift main():
    println("{rectangle_area(width: 3, height: 4)}")
```

Output:

```text
12
```

Use named arguments when the names add information. Use positional arguments
when the call is obvious.

Parameter defaults use `<-`, for example `greeting: String <- "Hello"`.

## Function values and closures

Functions are values. A parameter typed `(Int) -> Int` accepts both named
functions and anonymous closures written with vertical bars:

```nv
derive apply(f: (Int) -> Int, x: Int) -> Int:
    f(x)

shift main():
    let base: 10
    let add: \[base](x) => x + base
    println("{add(5)} {apply(\n => n * 3, 4)}")
```

Output:

```text
15 12
```

Closures use `\x => body` and `\(x, y) => body`; captures are explicit in
`\[captures](parameters) => body`. Zero-parameter closures use `() => body`.

## Generic functions

Put type parameters in square brackets after the name; calls infer them:

```nv
derive identity[T](x: T) -> T:
    x

shift main():
    println("{identity(2)} {identity("hi")}")
```

Output:

```text
2 hi
```

See [Generics and closures](/docs/language/generics-and-closures) for generic
structs and bounds.

## Call before definition

Top-level functions can be called from anywhere in the file, including before
their declaration:

```nv
shift main():
    println("{later(3)}")

derive later(n: Int) -> Int:
    n + 1
```

Output:

```text
4
```

## Recursion

Functions can call themselves. A returning `if`/`else` gives recursion a clean
base case:

```nv
derive factorial(n: Int) -> Int:
    if n <= 1:
        1
    else:
        n * factorial(n - 1)

shift main():
    println("{factorial(5)}")
```

Output:

```text
120
```

## One function, three sizes

Like every construct, functions have a size ladder:

```nv
// Minimal: one expression, inline
derive double(n: Int) -> Int: n * 2

// Compact guards: one check per line
derive clamp(n: Int, low: Int, high: Int) -> Int:
    if n < low:
        return low
    if n > high:
        return high
    n

// Expanded: room for names and steps
derive label_for(score: Int) -> String:
    let passing: 60
    if score >= passing:
        "pass"
    else:
        "try again"
```

The guard version stays readable because each check does exactly one thing. The
`if` conditions compare two names, so the body is indented; inline bodies work
best when the condition ends in a literal, like `if n < 0: return "negative"`.
If the condition ends in a bare name, wrap it in parentheses:
`if (n < limit): return "negative"`.

## `main` is just a function

`main` is the entry point, but otherwise it is an ordinary function:

```nv
shift banner(title: String):
    println("== {title} ==")

shift main():
    banner("Noctivue")
```

Output:

```text
== Noctivue ==
```

`main` takes no parameters and is called for you.

## Next

Decide when code runs with [control flow](/docs/language/control-flow).
