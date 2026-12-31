---
title: Contracts and extensions
description: Declare behavioral contracts and implement them with statically dispatched extensions.
sidebar_position: 15
---

# Contracts and extensions

A `contract` names method signatures. An `extend` block supplies those
methods for a type. Methods use an explicit `self` parameter, normally
borrowed as `&Self` or `&mut Self`.

## Declaring and implementing a contract

```nv
contract Adder:
    add(self: &Self, n: Int) -> Int

archetype Counter:
    value: Int

extend Counter with Adder:
    add(self: &Counter, n: Int) -> Int:
        self.value + n

shift main():
    let counter: Counter(value: 5)
    println("{counter.add(3)}")
```

Output:

```text
8
```

The implementation signature includes the receiver parameter. Extensions can
define several contract methods, and calls resolve statically.

## Generic bounds

Inline bounds constrain generic parameters:

```nv
contract Adder:
    add(self: &Self, n: Int) -> Int

derive bump[T: Adder](value: &T) -> Int:
    value.add(1)
```

A contract can also be used as a parameter type. Generic bounds use static
dispatch; the initial contract system does not include dynamic contract
objects, associated types, or specialization.

## Coherence

At most one extension may implement a given type/contract pair. This keeps
method lookup deterministic regardless of import order. An extension must be
declared in the package that defines either its type or its contract.

Free functions remain available when a method would obscure the operation.
