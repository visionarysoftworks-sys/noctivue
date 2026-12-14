---
title: A program that grows
description: Build one small checkout program in eight stages, from a single line to multiple modules.
sidebar_position: 1
---

# A program that grows

This guide writes the same program at increasing levels of difficulty. Each
stage runs, and each stage adds exactly one idea.

Start a file called `shop.nv` and keep extending it.

## Stage 1 — One line

```nv
main(): println("Shop open")
```

```text
Shop open
```

A minimal `main` is enough to run something.

## Stage 2 — Values and arithmetic

```nv
main():
    let price = 3
    let quantity = 4
    println("total={price * quantity}")
```

```text
total=12
```

`let` binds names; interpolation builds the message.

## Stage 3 — A list and a loop

```nv
main():
    let prices = [3, 5, 7]
    var total = 0
    for price in prices:
        total = total + price
    println("total={total}")
```

```text
total=15
```

`var` is used because `total` changes. The loop body is an indented block.

## Stage 4 — A function

```nv
fn total_of(prices: [Int]) -> Int:
    var total = 0
    for price in prices:
        total = total + price
    total

main():
    println("total={total_of([3, 5, 7])}")
```

```text
total=15
```

The last expression (`total`) is the return value. The function now has a name
and can be tested on its own.

## Stage 5 — A struct

Prices alone stop telling the story once a basket has different products.

```nv
struct Item:
    name: String
    price: Int

fn total_of(items: [Item]) -> Int:
    var total = 0
    for item in items:
        total = total + item.price
    total

main():
    let basket = [
        Item { name: "tea", price: 3 },
        Item { name: "cake", price: 5 }
    ]
    println("total={total_of(basket)}")
```

```text
total=8
```

The function is the same shape as Stage 4; only the element type changed.

## Stage 6 — An enum and matching

Different categories get different treatment. An enum names the possibilities,
and `match` handles each one.

```nv
enum Category:
    Food
    Tool

struct Item:
    name: String
    price: Int
    category: Category

fn discount(category: Category) -> Int:
    match category:
        Food: 1
        Tool: 0

fn total_of(items: [Item]) -> Int:
    var total = 0
    for item in items:
        total = total + item.price - discount(item.category)
    total

main():
    let basket = [
        Item { name: "tea", price: 3, category: Food },
        Item { name: "hammer", price: 20, category: Tool }
    ]
    println("total={total_of(basket)}")
```

```text
total=22
```

The `match` is the last statement of `discount`, so its arm values become the
return value.

## Stage 7 — A `Result` for invalid input

A checkout function should refuse a nonsensical quantity. `Result` makes the
failure explicit instead of silent.

```nv
enum Category:
    Food
    Tool

struct Item:
    name: String
    price: Int
    category: Category

fn discount(category: Category) -> Int:
    match category:
        Food: 1
        Tool: 0

fn checkout(item: Item, quantity: Int) -> Result<Int, String>:
    if quantity <= 0:
        Err("quantity must be positive")
    else:
        let unit = item.price - discount(item.category)
        Ok(unit * quantity)

main():
    let tea = Item { name: "tea", price: 3, category: Food }
    let hammer = Item { name: "hammer", price: 20, category: Tool }

    match checkout(tea, 3):
        Ok(total): println("tea total={total}")
        Err(message): println("tea error: {message}")

    match checkout(hammer, 0):
        Ok(total): println("hammer total={total}")
        Err(message): println("hammer error: {message}")
```

```text
tea total=6
hammer error: quantity must be positive
```

The caller cannot forget the error case: `match` makes it a branch.

## Stage 8 — Two files

Finally, move the shop logic into a module and leave `main` in the entry file.

```text
shop/
├── lib/
│   ├── main.nv
│   └── shop.nv
└── nestpkg.nvpm
```

`lib/shop.nv`:

```nv
export enum Category:
    Food
    Tool

export struct Item:
    name: String
    price: Int
    category: Category

export fn discount(category: Category) -> Int:
    match category:
        Food: 1
        Tool: 0

export fn total_of(items: [Item]) -> Int:
    var total = 0
    for item in items:
        total = total + item.price - discount(item.category)
    total
```

`lib/main.nv`:

```nv
import shop

main():
    let basket = [
        Item { name: "tea", price: 3, category: Food },
        Item { name: "hammer", price: 20, category: Tool }
    ]
    println("total={total_of(basket)}")
```

Run from the project root:

```bash
noct run
```

```text
total=22
```

Only the entry file needs `main`. `shop.nv` exports declarations for `main.nv`
to use.

## What each stage added

| Stage | Idea | New syntax |
|---|---|---|
| 1 | run something | `main`, `println` |
| 2 | name values | `let`, interpolation |
| 3 | repeat work | list, `var`, `for` |
| 4 | reuse logic | `fn`, return type |
| 5 | model data | `struct`, construction |
| 6 | model choices | `enum`, `match` |
| 7 | model failure | `Result`, `Ok`/`Err` |
| 8 | split files | `export`, `import` |

## Exercises

1. Add a third category and its discount.
2. Change `checkout` to reject quantities above a limit.
3. Write assertions for the totals using the [testing](/docs/language/testing)
   pattern.
4. Rewrite `total_of` using compact guards where it stays readable.

When a stage stops being comfortable, that is the signal to read the matching
language chapter rather than to keep extending the file.
