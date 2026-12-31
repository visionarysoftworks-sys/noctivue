---
title: Archetypes
description: Group named fields into a Noctivue archetype, then construct, read,
  and update it.
sidebar_position: 8
---

# Archetypes

An `archetype` groups named fields into one product value. Use it when several
pieces of data belong together.

```nv
archetype Point:
    x: Int
    y: Int
```

Each field has a name and a type.

## Constructing an archetype

Create a value by naming the type and supplying every field:

```nv
archetype Point:
    x: Int
    y: Int

shift main():
    let origin: Point(x: 0, y: 0)
    let corner: Point(x: 3, y: 4)
    println("{origin.x},{origin.y}")
    println("{corner.x},{corner.y}")
```

Output:

```text
0,0
3,4
```

The field names make the call site readable. `Point(x: 3, y: 4)` says what
each number means.

## Reading and updating fields

Use `.` to read a field, and assign to it to update:

```nv
archetype Counter:
    value: Int

shift main():
    var counter: Counter(value: 0)
    println("start: {counter.value}")
    counter.value: 5
    println("now: {counter.value}")
```

Output:

```text
start: 0
now: 5
```

## Passing and returning archetypes

Archetypes are ordinary values. Functions can take them and return them:

```nv
archetype Rectangle:
    width: Int
    height: Int

derive area(r: Rectangle) -> Int:
    r.width * r.height

derive grown(r: Rectangle, by: Int) -> Rectangle:
    Rectangle(width: r.width + by, height: r.height + by)

shift main():
    let small: Rectangle(width: 3, height: 4)
    let large: grown(small, 2)
    println("small={area(small)} large={area(large)}")
```

Output:

```text
small=12 large=30
```

`grown` builds and returns a new `Rectangle`; the original `small` is unchanged.

## Archetypes in lists

Archetypes become useful quickly when combined with lists:

```nv
archetype Item:
    name: String
    price: Int

shift main():
    let items: [
        Item(name: "tea", price: 3),
        Item(name: "cake", price: 5)
    ]
    var total: 0
    for item in items:
        total: total + item.price
    println("{items.length} items, total={total}")
```

Output:

```text
2 items, total=8
```

## Methods through contracts

`extend Type with Contract` implements explicit methods. `self` is an ordinary
parameter, usually a shared or mutable borrow:

```nv
contract Sum:
    sum(self: &Self) -> Int

archetype Point:
    x: Int
    y: Int

extend Point with Sum:
    sum(self: &Point) -> Int:
        self.x + self.y

shift main():
    let p: Point(x: 1, y: 2)
    println("{p.sum()}")
```

Output:

```text
3
```

The [Contracts and extensions](/docs/language/traits-and-impl) chapter covers
contract declarations, extensions, and bounds.

## Current limits

- **No update spread.** Build a replacement value by naming every field.
- **One extension per type/contract pair.** Extensions use static dispatch and
  must not overlap.

Free functions that take the archetype as a parameter are always the safe
fallback:

```nv
archetype Point:
    x: Int
    y: Int

derive sum(p: Point) -> Int:
    p.x + p.y

shift main():
    let p: Point(x: 1, y: 2)
    println("{sum(p)}")
```

Output:

```text
3
```

Ownership and borrowing rules are covered in
[Pointers and unsafe](/docs/language/pointers-and-unsafe).

## Next

Model choices with [states and routes](/docs/language/enums-and-match).
