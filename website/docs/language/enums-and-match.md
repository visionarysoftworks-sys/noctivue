---
title: Enums and matching
description: Model choices with enums and destructure them with match.
sidebar_position: 9
---

# Enums and matching

Enums describe a value that is one of several variants. Each variant can carry
data or stand alone.

```nv
enum Shape:
    Circle(Float)
    Square(Float)
    Unknown
```

`Circle` and `Square` carry a `Float`. `Unknown` has no payload, so it is written
without parentheses, both when constructing and when matching.

## Constructing variants

```nv
enum Shape:
    Circle(Float)
    Square(Float)
    Unknown

main():
    let c = Circle(2.0)
    match c:
        Circle(r): println("circle with radius {r}")
        _: println("another shape")
```

Output:

```text
circle with radius 2
```

A variant with a payload is written `Circle(2.0)`. A variant without one is
written as a bare name: `Unknown`.

## Matching

`match` chooses the first arm whose pattern fits. A payload variant binds its
data to a name:

```nv
enum Shape:
    Circle(Float)
    Square(Float)
    Unknown

fn area(shape: Shape) -> Float:
    match shape:
        Circle(r): 3.0 * r * r
        Square(a): a * a
        Unknown: 0.0

main():
    println("{area(Circle(2.0))}")
    println("{area(Square(3.0))}")
    println("{area(Unknown)}")
```

Output:

```text
12
9
0
```

Each arm's expression becomes the function's return value because the `match` is
the last statement in `area`.

## Guards and wildcards

An arm can add an `if` guard, and `_` matches anything:

```nv
fn classify(n: Int) -> String:
    match n:
        0: "zero"
        x if x < 0: "negative"
        _: "positive"

main():
    println(classify(0))
    println(classify(-5))
    println(classify(8))
```

Output:

```text
zero
negative
positive
```

Arms are tried from top to bottom, so put the specific cases first.

## `match` is a statement

You cannot assign a `match` to a variable. This is not valid today:

```nv
// Not valid
let label = match shape:
    Circle(r): "circle"
    _: "other"
```

Use a function, or assign inside an indented arm block when the `match` is not
the function's final statement. The [gaps page](/docs/reference/gaps) records
this limit.

```nv
enum Shape:
    Circle(Float)
    Square(Float)
    Unknown

fn label(shape: Shape) -> String:
    match shape:
        Circle(r): "circle"
        Square(a): "square"
        _: "other"

main():
    println(label(Circle(1.0)))
    println(label(Unknown))
```

Output:

```text
circle
other
```

## Inline expressions or indented blocks

An arm can be an inline expression, as above, or an indented block when it needs
several statements:

```nv
fn parse(n: Int) -> Result<Int, String>:
    if n > 0:
        Ok(n)
    else:
        Err("bad")

main():
    var total = 0
    match parse(3):
        Ok(value):
            total = total + value
        Err(message):
            println("error: {message}")
    println("total={total}")
```

Output:

```text
total=3
```

The inline form is for one expression. The indented form is for statements.
Writing `Ok(value): total = total + value` on one line is not accepted.

## `Option` and `Result` are enums

The two most common enums are built in:

```nv
Option<Int>          // Some(Int) or None
Result<Int, String>  // Ok(Int) or Err(String)
```

They match like any other enum. See
[Options and results](/docs/language/options-and-results).

## Next

Handle absence and failure explicitly with
[`Option` and `Result`](/docs/language/options-and-results).
