---
title: Functions
description: Declare, call, and return values from functions in Noctivue.
sidebar_position: 4
---

# Functions

A function groups a computation under a name. Noctivue functions are declared
with `fn`, typed parameters, and an optional return type.

```nv
fn double(n: Int) -> Int:
    n * 2

main():
    println("{double(21)}")
```

Output:

```text
42
```

## Prefer `fn`, but it is optional

The `fn` keyword is optional. The parser can recognize a lowercase name
followed by a parameter list as a function:

```nv
double(n: Int) -> Int:
    n * 2
```

Both declarations are valid and behave identically. **Use `fn` by default.**
It is the clearest signal to a reader, it reads like the rest of the language,
and it keeps tools and searches unambiguous. Drop it only when the declaration
is small and the surrounding code already makes the shape obvious.

The same advice applies to `struct` in [structs](/docs/language/structs): the
keyword is optional, but preferred.

## Returning a value

The last expression in the body is the return value:

```nv
fn greeting(name: String) -> String:
    "Hello, {name}!"

main():
    println(greeting("Ada"))
```

Output:

```text
Hello, Ada!
```

You can also return early with `return`. This is useful for guards:

```nv
fn sign(n: Int) -> String:
    if n > 0:
        return "positive"
    if n < 0:
        return "negative"
    return "zero"

main():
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
fn announce(message: String):
    println(message)

main():
    announce("Ready.")
```

Output:

```text
Ready.
```

## Parameters

Each parameter needs a name and a type:

```nv
fn rectangle_area(width: Int, height: Int) -> Int:
    width * height

main():
    println("{rectangle_area(3, 4)}")
```

Output:

```text
12
```

Parameter types are required in the current parser. `fn add(a, b):` is a syntax
error; write `fn add(a: Int, b: Int) -> Int:`.

### Named arguments

Calls may name their arguments. This is most useful when two parameters have
the same type and position is easy to mix up:

```nv
fn rectangle_area(width: Int, height: Int) -> Int:
    width * height

main():
    println("{rectangle_area(width: 3, height: 4)}")
```

Output:

```text
12
```

Use named arguments when the names add information. Use positional arguments
when the call is obvious.

:::note Default values are not applied yet
Parameters with defaults (`greeting: String = "Hello"`) parse, but calls must
still supply every argument in this build. See
[What Noctivue can't do yet](/docs/reference/gaps).
:::

## Function values and closures

Functions are values. A parameter typed `(Int) -> Int` accepts both named
functions and anonymous closures written with vertical bars:

```nv
fn apply(f: (Int) -> Int, x: Int) -> Int:
    f(x)

main():
    let base = 10
    let add = |x| x + base
    println("{add(5)} {apply(|n| n * 3, 4)}")
```

Output:

```text
15 12
```

A closure captures the value a name has when the closure is created.
Closure parameters are untyped (the type comes from how the closure is used),
and zero-parameter closures are not written with `||` yet. The
[Generics and closures](/docs/language/generics-and-closures) chapter covers
both in detail.

## Generic functions

Put a type parameter in angle brackets after the name; calls infer it:

```nv
fn identity<T>(x: T) -> T:
    x

main():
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
main():
    println("{later(3)}")

fn later(n: Int) -> Int:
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
fn factorial(n: Int) -> Int:
    if n <= 1:
        1
    else:
        n * factorial(n - 1)

main():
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
fn double(n: Int) -> Int: n * 2

// Compact guards: one check per line
fn clamp(n: Int, low: Int, high: Int) -> Int:
    if n < low:
        return low
    if n > high:
        return high
    n

// Expanded: room for names and steps
fn label_for(score: Int) -> String:
    let passing = 60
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
fn banner(title: String):
    println("== {title} ==")

main():
    banner("Noctivue")
```

Output:

```text
== Noctivue ==
```

`main` takes no parameters and is called for you.

## Next

Decide when code runs with [control flow](/docs/language/control-flow).
