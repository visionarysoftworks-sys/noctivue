---
title: Generics and closures
description: Write functions and structs over type parameters, and pass anonymous functions that capture surrounding values.
sidebar_position: 14
---

# Generics and closures

Type parameters make a computation reusable across types. Closures let you
write a function value where it is used.

## Generic functions

Put type parameters in square brackets after the function name. Calls infer
type arguments from the values you pass:

```nv
derive identity[T](x: T) -> T:
    x

shift main():
    println("{identity(2)} {identity("hi")}")
```

Output:

```text
2 hi
```

## Generic archetypes

Product data can carry type parameters too:

```nv
archetype Box[T]:
    value: T

shift main():
    let boxed: Box(value: 5)
    println("{boxed.value}")
```

Output:

```text
5
```

## Closures

A closure is an anonymous function introduced with `\` and separated from its
body by `=>`:

```nv
shift main():
    let add: \(a, b) => a + b
    println("{add(2, 3)}")
```

Output:

```text
5
```

The compiler infers closure parameter types from how the closure is used.
Closures may be explicitly typed when a function type is needed.

A zero-parameter closure is written `() => expression`.

## Function values and captures

A closure can be passed wherever a function type is expected. It can also read
values from the scope where it was created:

```nv
derive apply(f: (Int) -> Int, x: Int) -> Int:
    f(x)

shift main():
    let base: 10
    let add: \[base](x) => x + base
    println("{add(5)} {apply(\n => n * 3, 4)}")
```

Output:

```text
15 12
```

A closure lists captured values explicitly. Mutable captures must use the
appropriate borrow and follow the ownership rules:

```nv
shift main():
    var count: 1
    let current: \[count](unit) => count
    count: 5
    println("{current(0)} {count}")
```

Output:

```text
1 5
```

The capture uses the value at closure creation. Use an explicit mutable
reference capture only when shared mutation is intended.

## Function types and bounds

Function types can themselves use type parameters. Contracts express static
capabilities, and an inline bound constrains a generic parameter:

```nv
contract Transform:
    apply(self: &Self, value: Int) -> Int

derive apply_twice[T: Transform](transform: &T, value: Int) -> Int:
    transform.apply(transform.apply(value))
```

See [Contracts and extensions](/docs/language/traits-and-impl).

## Next

Reuse behavior across types with
[contracts and extensions](/docs/language/traits-and-impl).
