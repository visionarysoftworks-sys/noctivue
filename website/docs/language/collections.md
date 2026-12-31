---
title: Collections
description: Lists in Noctivue — literals, indexing, length, iteration, and assignment.
sidebar_position: 6
---

# Collections

The core collection today is the **list**. Lists are written with square
brackets and can hold values of one type.

```nv
shift main():
    let numbers: [3, 1, 2]
    println("{numbers.length}")
    println("{numbers[0]}")
    println("{numbers[2]}")
```

Output:

```text
3
3
2
```

Indexes start at `0`.

## Typing a list

The element type is inferred from the literal. Annotate when the list starts
empty or when the type is the point:

```nv
shift main():
    let scores: [Int] <- [90, 85, 77]
    let names: [String] <- ["Ada", "Grace"]
    let empty: [Int] <- []
    println("{scores.length} {names.length} {empty.length}")
```

Output:

```text
3 2 0
```

## Changing an element

Index assignment updates an existing slot:

```nv
shift main():
    var values: [10, 20, 30]
    values[1]: 99
    println("{values[0]} {values[1]} {values[2]}")
```

Output:

```text
10 99 30
```

## Iterating

`for` visits each element in order:

```nv
shift main():
    let values: [3, 5, 7]
    var total: 0
    for value in values:
        total: total + value
    println("total={total}")
```

Output:

```text
total=15
```

The loop body is usually an indented block. A single inline statement after
the colon works for a range or list literal (see
[Control flow](/docs/language/control-flow)):

```nv
shift main():
    for n in 1..4: print("{n}")
    println("")
```

Output:

```text
123
```

For a variable list (`for item in items: print(item)`), use a block; the inline
form is rejected today.

You can also iterate a list literal directly:

```nv
shift main():
    for name in ["Ada", "Grace", "Linus"]:
        println("hello, {name}")
```

Output:

```text
hello, Ada
hello, Grace
hello, Linus
```

## Lists of structs

Lists hold user-defined values too. This is how most small data-oriented
programs begin:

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

## Growing a list

`push(value)` appends to a list declared with `var`:

```nv
shift main():
    var values: [1, 2]
    values.push(3)
    values.push(4)
    println("{values.length} {values[0]} {values[3]}")
```

Output:

```text
4 1 4
```

`push` requires a mutable local binding declared with `var`. Calling it on a
`let` list is rejected with `list.push requires a mutable local binding
declared with var`.

## Fixed-size arrays

A fixed array has the type `[T; N]` and stores exactly `N` values inline:

```nv
shift main():
    var xs: [Int; 3] <- [1, 2, 3]
    xs[1]: 9
    var total: 0
    for x in xs:
        total: total + x
    println("{xs[0]} {xs[1]} {xs[2]} {total} {sizeof(xs)}")
```

Output on a 64-bit target:

```text
1 9 3 13 24
```

Fixed arrays support literal construction, index read and write, iteration,
and parameters typed `[T; N]`. Use `sizeof(xs)` for the byte size; there is no
`.length` field on a fixed array today, because the length is already part of
its type. Fixed-array indexing is not implemented in the NIR VM yet
(`noct run-vm` reports `VM error: type mismatch in list_index`); use
`noct run`.

## What is not available yet

The list methods you may expect from other languages are **not usable** in the
current build:

```nv
// Does not produce a usable list today
let doubled: values.map(\n => n * 2)
let evens: values.filter(\n => n % 2 == 0)
values.sort(\(a, b) => a - b)
```

These calls parse and pass the checker, but fail at run time with errors such
as `undefined name __list_map__` and `undefined name __list_sort__`. Write the
loop explicitly instead:

```nv
shift main():
    let values: [1, 2, 3, 4]
    var total: 0
    for n in values:
        if n % 2 == 0:
            total: total + n
    println("even total={total}")
```

Output:

```text
even total=6
```

`.first`, `.last`, and `.reduce` are rejected as unknown list methods, and
slicing a list (`values[1..3]`) fails at run time with
`invalid index operation`. Use indexing, `.length`, and explicit loops. The
[What Noctivue can't do yet](/docs/reference/gaps) page lists these gaps and
their workarounds.

## Next

Work with text in [strings](/docs/language/strings).
