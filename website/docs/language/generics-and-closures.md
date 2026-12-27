---
title: Generics and closures
description: Write functions and structs over type parameters, and pass anonymous functions that capture surrounding values.
sidebar_position: 14
---

# Generics and closures

Two tools help you write a piece of logic once and reuse it with different
values: type parameters and anonymous functions.

## Generic functions

Put a type parameter in angle brackets after the function name. Calls infer
the type argument from the values you pass:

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

## Generic structs

Structs can carry type parameters too:

```nv
struct Box<T>:
    value: T

main():
    let boxed = Box { value: 5 }
    println("{boxed.value}")
```

Output:

```text
5
```

## Closures

A closure is an anonymous function written with vertical bars around its
parameters:

```nv
main():
    let add = |a, b| a + b
    println("{add(2, 3)}")
```

Output:

```text
5
```

Closure parameters do not carry type annotations today: write `|x| x * 2`,
not `|x: Int| x * 2`. The compiler learns the parameter types from how the
closure is used.

A closure with no parameters is not written as `||` today, because `||` is
the boolean-or operator. Use a named function when you have no arguments to
take.

## Function values and captures

A closure can be passed wherever a function type is expected. It can also read
values from the scope where it was created:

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

A closure captures the **value** a name has when the closure is created. It
does not observe later changes to the outer variable:

```nv
main():
    var count = 1
    let current = |unit| count
    count = 5
    println("{current(0)} {count}")
```

Output:

```text
1 5
```

Pass state as a parameter or return an updated value when you need it to
change.

## Current limits

- Zero-parameter closures (`|| expr`) are not parsed; use a named function.
- Closure parameters are untyped; type annotations on parameters are rejected.
- Captures are snapshots. Closures cannot share mutable captured state with
  the enclosing scope yet.
- Generics cover simple functions, structs, and trait bounds. Generic `impl`
  blocks and dynamic dispatch are not part of the working surface yet; see
  [Traits and impl](/docs/language/traits-and-impl) and
  [What Noctivue can't do yet](/docs/reference/gaps).

## Next

Reuse behavior across types with [traits and impl](/docs/language/traits-and-impl).
