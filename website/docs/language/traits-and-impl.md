---
title: Traits and impl
description: Declare trait method signatures, implement them for a struct, and call methods on values.
sidebar_position: 15
---

# Traits and impl

A trait names a set of methods. An `impl` block supplies those methods for a
type. Methods are called with `.` on a value, and the receiver is available
inside the method as `self`.

## Declaring and implementing a trait

```nv
trait Adder:
    fn add(n: Int) -> Int

struct Counter:
    value: Int

impl Adder for Counter:
    fn add(n: Int) -> Int:
        self.value + n

main():
    let counter = Counter { value: 5 }
    println("{counter.add(3)}")
```

Output:

```text
8
```

Trait declarations list method signatures. `impl Trait for Type` provides the
bodies; the trait signature does not list a receiver, and the implementation
reads fields through `self`.

A trait can have several methods:

```nv
trait Shape:
    fn area() -> Int
    fn name() -> String

struct Box:
    w: Int

impl Shape for Box:
    fn area() -> Int:
        self.w * self.w
    fn name() -> String:
        "box"

main():
    let b = Box { w: 4 }
    println("{b.name()} {b.area()}")
```

Output:

```text
box 16
```

## Trait bounds

A trait can be used as a parameter type, or as a bound on a generic function:

```nv
trait Adder:
    fn add(n: Int) -> Int

struct Counter:
    value: Int

impl Adder for Counter:
    fn add(n: Int) -> Int:
        self.value + n

fn bump(a: Adder) -> Int:
    a.add(1)

fn bump_generic<T: Adder>(a: T) -> Int:
    a.add(1)

main():
    let counter = Counter { value: 4 }
    println("{bump(counter)} {bump_generic(counter)}")
```

Output:

```text
5 5
```

## Current limits

- **No inherent methods.** An `impl` block without a trait (`impl Counter:`)
  does not register methods in this build. Declare a trait and implement it,
  or write a free function that takes the value.
- **One implementation per trait.** Trait calls resolve statically for a
  single implementation of each trait. If two structs implement the same
  trait, calls fail with `trait method ... is ambiguous`; use separate traits
  or free functions for now.
- **No dynamic dispatch.** Trait objects and vtable-based calls are not part
  of the working surface yet.

See [What Noctivue can't do yet](/docs/reference/gaps) for the full list of
gaps and workarounds.
