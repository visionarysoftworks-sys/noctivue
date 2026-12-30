---
title: One program, three sizes
description: Minimal, compact, and expanded Noctivue forms.
sidebar_position: 1
---

# One program, three sizes

Noctivue keeps a consistent role-first shape across three density levels:

| Level | Shape | Use |
|---|---|---|
| Minimal | one call or expression | a single obvious action |
| Compact | `:` followed by a body on the same line | guards and tiny helpers |
| Expanded | `:` followed by an indented block | real programs |

The same declaration can be rendered at different densities:

```nv
// Minimal/compact
derive double(value: Int) -> Int: value * 2

// Expanded
derive double(value: Int) -> Int:
    let doubled: value * 2
    doubled
```

## Entry points

Effect-capable entry points use `shift`:

```nv
shift main(): println("Hello, Noctivue!")
```

For multiple steps, expand the block:

```nv
shift main():
    let reader: "Noctivue"
    println("Hello, {reader}!")
```

## Declarations

Use explicit role words for every declaration:

```nv
archetype Point:
    x: Int
    y: Int

state Shape:
    Circle(radius: Float)
    Square(side: Float)

derive distance(a: Point, b: Point) -> Int:
    let dx: a.x - b.x
    let dy: a.y - b.y
    dx * dx + dy * dy

shift main():
    let point: Point(x: 3, y: 4)
    println("{distance(Point(x: 0, y: 0), point)}")
```

`derive` means pure, `shift` means effect-capable, `archetype` means product
data, and `state` means closed-sum data.

## Bindings and updates

```nv
let name: "Ada"
let age: Int <- 36
var count: 0
count: count + 1
```

Unyped bindings use `: value`; typed bindings use `: Type <- value`. Updates use
the same colon form. Lone `=` and compound assignments are removed.

## Decisions

Use `if`/`else` for ordinary conditions and `route` for finite, exhaustive,
value-producing decisions:

```nv
derive label(n: Int) -> String:
    route n:
        0: "zero"
        value if value < 0: "negative"
        otherwise: "positive"
```

## Blocks

Indentation is the normal block form. Braces express the same block, and
semicolons separate statements only inside explicit brace blocks:

```nv
shift main(): { println("a"); println("b") }
```
