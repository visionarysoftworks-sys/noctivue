---
title: Structs
description: Group named fields into a Noctivue struct, then construct, read, and update it.
sidebar_position: 8
---

# Structs

A struct groups named fields into one value. Use a struct when several pieces of
data belong together.

```nv
struct Point:
    x: Int
    y: Int
```

Each field has a name and a type.

## Constructing a struct

Create a value by naming the type and supplying every field:

```nv
struct Point:
    x: Int
    y: Int

main():
    let origin = Point { x: 0, y: 0 }
    let corner = Point { x: 3, y: 4 }
    println("{origin.x},{origin.y}")
    println("{corner.x},{corner.y}")
```

Output:

```text
0,0
3,4
```

The field names make the call site readable. `Point { x: 3, y: 4 }` says what
each number means; `Point(3, 4)` would not.

## Reading and updating fields

Use `.` to read a field, and assign to it to update:

```nv
struct Counter:
    value: Int

main():
    let counter = Counter { value: 0 }
    println("start: {counter.value}")
    counter.value = 5
    println("now: {counter.value}")
```

Output:

```text
start: 0
now: 5
```

## Passing and returning structs

Structs are ordinary values. Functions can take them and return them:

```nv
struct Rectangle:
    width: Int
    height: Int

fn area(r: Rectangle) -> Int:
    r.width * r.height

fn grown(r: Rectangle, by: Int) -> Rectangle:
    Rectangle { width: r.width + by, height: r.height + by }

main():
    let small = Rectangle { width: 3, height: 4 }
    let large = grown(small, 2)
    println("small={area(small)} large={area(large)}")
```

Output:

```text
small=12 large=30
```

`grown` builds and returns a new `Rectangle`; the original `small` is unchanged.

## Structs in lists

Structs become useful quickly when combined with lists:

```nv
struct Item:
    name: String
    price: Int

main():
    let items = [
        Item { name: "tea", price: 3 },
        Item { name: "cake", price: 5 }
    ]
    var total = 0
    for item in items:
        total = total + item.price
    println("{items.length} items, total={total}")
```

Output:

```text
2 items, total=8
```

## Concise or explicit?

You can omit the `struct` keyword when the declaration is a capitalized name
with a field block:

```nv
Point:
    x: Int
    y: Int
```

This is valid and produces the same type as `struct Point:`. **Prefer writing
`struct`.** It is one word, it removes any doubt about what the block declares,
and it matches the way these docs talk about types. The concise form exists for
code that has already established its conventions.

## Methods through traits

`impl Trait for Type` blocks add methods that can be called with `.` on a
value; inside the method, `self` refers to the receiver:

```nv
trait Sum:
    fn sum() -> Int

struct Point:
    x: Int
    y: Int

impl Sum for Point:
    fn sum() -> Int:
        self.x + self.y

main():
    let p = Point { x: 1, y: 2 }
    println("{p.sum()}")
```

Output:

```text
3
```

The [Traits and impl](/docs/language/traits-and-impl) chapter covers trait
declarations, multiple methods, and bounds.

## Current limits

- **No struct update spread.** `Point { ...p, x: 9 }` is not supported (it
  fails with `undefined name Point.y`). Build the new value by naming every
  field: `Point { x: 9, y: p.y }`.
- **No inherent methods.** An `impl Point:` block does not register methods
  in this build; use a trait implementation or a free function.
- **One trait implementation at a time.** If two structs implement the same
  trait, calls fail as ambiguous; use distinct traits or free functions.

Free functions that take the struct as a parameter are always the safe
fallback:

```nv
struct Point:
    x: Int
    y: Int

fn sum(p: Point) -> Int:
    p.x + p.y

main():
    let p = Point { x: 1, y: 2 }
    println("{sum(p)}")
```

Output:

```text
3
```

The [What Noctivue can't do yet](/docs/reference/gaps) page tracks these gaps
and their workarounds.

## Next

Model choices with [enums and matching](/docs/language/enums-and-match).
