---
title: Collections
description: Lists in Noctivue — literals, indexing, length, iteration, and assignment.
sidebar_position: 6
---

# Collections

The core collection today is the **list**. Lists are written with square
brackets and can hold values of one type.

```nv
main():
    let numbers = [3, 1, 2]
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
main():
    let scores: [Int] = [90, 85, 77]
    let names: [String] = ["Ada", "Grace"]
    let empty: [Int] = []
    println("{scores.length} {names.length} {empty.length}")
```

Output:

```text
3 2 0
```

## Changing an element

Index assignment updates an existing slot:

```nv
main():
    let values = [10, 20, 30]
    values[1] = 99
    println("{values[0]} {values[1]} {values[2]}")
```

Output:

```text
10 99 30
```

## Iterating

`for` visits each element in order:

```nv
main():
    let values = [3, 5, 7]
    var total = 0
    for value in values:
        total = total + value
    println("total={total}")
```

Output:

```text
total=15
```

The loop body must be a block:

```nv
for value in values:
    println("{value}")
```

An inline body (`for value in values: println(...)`) is not accepted in the
current parser.

You can also iterate a list literal directly:

```nv
main():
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

## What is not available yet

The collection methods you may expect from other languages are **not usable** in
the current build:

```nv
// Does not produce a usable list today
let doubled = values.map(|n| n * 2)
let evens = values.filter(|n| n % 2 == 0)
```

Both parse but return no value, so there is nothing to print or iterate. Write
the loop explicitly instead:

```nv
main():
    let values = [1, 2, 3, 4]
    var total = 0
    for n in values:
        if n % 2 == 0:
            total = total + n
    println("even total={total}")
```

Output:

```text
even total=6
```

There is also no documented append operation yet. Build the literal you need, or
compute a new total from the values you have. The
[Language status](/docs/reference/status) page records the gap.

## Next

Work with text in [strings](/docs/language/strings).
