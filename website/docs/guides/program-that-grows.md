---
title: A program that grows
description: Build a checkout program through the redesigned Noctivue syntax.
sidebar_position: 1
---

# A program that grows

This guide grows one checkout program from a single entry point into types,
errors, and modules.

## 1. Entry point

```nv
shift main(): println("Shop open")
```

## 2. Values and arithmetic

```nv
shift main():
    let price: 3
    let quantity: 4
    println("total={price * quantity}")
```

## 3. Collections and updates

```nv
shift main():
    let prices: [3, 5, 7]
    var total: 0
    for price in prices:
        total: total + price
    println("total={total}")
```

## 4. A pure helper

```nv
derive total_of(prices: [Int]) -> Int:
    var total: 0
    for price in prices:
        total: total + price
    total

shift main():
    println("total={total_of([3, 5, 7])}")
```

## 5. Product data

```nv
archetype Item:
    name: String
    price: Int

derive total_of(items: [Item]) -> Int:
    var total: 0
    for item in items:
        total: total + item.price
    total

shift main():
    let basket: [
        Item(name: "tea", price: 3),
        Item(name: "cake", price: 5)
    ]
    println("total={total_of(basket)}")
```

## 6. Closed choices

```nv
state Category:
    Food
    Tool

archetype Item:
    name: String
    price: Int
    category: Category

derive discount(category: Category) -> Int:
    route category:
        Category.Food: 1
        Category.Tool: 0

derive total_of(items: [Item]) -> Int:
    var total: 0
    for item in items:
        total: total + item.price - discount(item.category)
    total

shift main():
    let basket: [
        Item(name: "tea", price: 3, category: Category.Food),
        Item(name: "hammer", price: 20, category: Category.Tool)
    ]
    println("total={total_of(basket)}")
```

## 7. Explicit failure

```nv
derive checkout(price: Int, quantity: Int) -> Result[Int, String]:
    if quantity <= 0:
        Result.Err(error: "quantity must be positive")
    else:
        Result.Ok(value: price * quantity)

shift main():
    route checkout(3, 3):
        Result.Ok(value: total): println("tea total={total}")
        Result.Err(error: message): println("tea error: {message}")

    route checkout(20, 0):
        Result.Ok(value: total): println("hammer total={total}")
        Result.Err(error: message): println("hammer error: {message}")
```

## 8. Public modules

Top-level declarations are public by default. Use `private` for a module-only
helper.

`lib/shop.nv`:

```nv
state Category:
    Food
    Tool

archetype Item:
    name: String
    price: Int
    category: Category

derive discount(category: Category) -> Int:
    route category:
        Category.Food: 1
        Category.Tool: 0

derive total_of(items: [Item]) -> Int:
    var total: 0
    for item in items:
        total: total + item.price - discount(item.category)
    total
```

`lib/main.nv`:

```nv
import shop

shift main():
    let basket: [
        shop::Item(name: "tea", price: 3, category: shop::Category.Food),
        shop::Item(name: "hammer", price: 20, category: shop::Category.Tool)
    ]
    println("total={shop::total_of(basket)}")
```
