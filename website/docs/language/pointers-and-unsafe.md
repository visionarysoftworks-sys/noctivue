---
title: Pointers and unsafe
description: Raw pointers, null, unsafe blocks, and memory layout with sizeof and alignof.
sidebar_position: 13
---

# Pointers and unsafe

Most Noctivue programs use values, lists, and structs and never need a raw
pointer. When you work close to memory, the language makes the boundary
explicit: taking an address is ordinary, and dereferencing or calling foreign
code lives in an `unsafe` block.

## Raw pointer types

| Type | Meaning |
|---|---|
| `*const T` | read-only pointer to a `T` |
| `*mut T` | pointer to a `T` that also allows writes |

`&value` produces a `*const T`; `&mut value` produces a `*mut T`. Taking an
address does not require `unsafe`:

```nv
main():
    var value = 7
    let p: *const Int = &value
    println("{p == null}")
```

Output:

```text
false
```

## Dereferencing in `unsafe`

`*ptr` reads the value a pointer points to. Writing through a `*mut T` uses
assignment. Both operations require an `unsafe:` block:

```nv
fn write(ptr: *mut Int, value: Int):
    unsafe:
        *ptr = value

fn read(ptr: *const Int) -> Int:
    unsafe:
        *ptr

main():
    var answer = 0
    write(&mut answer, 42)
    println("{read(&answer)}")
```

Output:

```text
42
```

Without `unsafe`, the type checker rejects the dereference:

```text
dereferencing a raw pointer requires an `unsafe` block
```

Keep `unsafe` blocks small. Everything inside one is your responsibility: the
compiler does not check that a pointer is non-null, points to a live value, or
has the right mutability.

## Null pointers

The `null` literal is assignable to raw pointer types. Compare pointers with
`==` and `!=`:

```nv
fn is_missing(ptr: *const Int) -> Bool:
    ptr == null

main():
    println("{is_missing(null)}")
```

Output:

```text
true
```

Use `Option<T>` rather than `null` for optional application values; see
[Options and results](/docs/language/options-and-results).

## Memory layout: `sizeof` and `alignof`

`sizeof(expr)` and `alignof(expr)` return an `Int`: the size in bytes and the
alignment of the expression's type. The argument is an **expression**, not a
type name: write `sizeof(1)` or `sizeof(pair)`, not `sizeof(Int)`.

```nv
main():
    println("{sizeof(1)} {sizeof(true)} {sizeof('a')}")
```

Output on a 64-bit target:

```text
8 1 4
```

Sizes depend on the target. Layout also includes padding, for example a struct
of `UInt8` followed by `UInt32` and a pointer:

```nv
#[repr(C)]
struct Header:
    kind: UInt8
    length: UInt32
    next: *const Header

main():
    let header = Header { kind: 1, length: 16, next: null }
    println("{sizeof(header)} {alignof(header)}")
```

Output on a 64-bit target:

```text
16 8
```

`#[repr(C)]` marks a struct for C-style layout when crossing a C boundary; see
[C interop](/docs/language/c-interop).

## Current limits

- **No pointer arithmetic yet.** Expressions such as `p + 1` and `p - p`
  exist in the type checker but do not offset in the current runtime (`p + 1`
  stays at `p`, and `p - p` is `0`); use list or fixed-array indexing instead.
- **Pointer-to-integer round trips are not portable across execution paths.**
  Native backends lower these unsafe casts as address conversions. The
  interpreter can reject a cast back when that address is not tracked as a
  live pointer in the current scope (for example, a pointer passed in from a
  caller). Compare pointers directly with `==` and `!=`; do not use integer
  casts as a pointer-identity mechanism.
- **Raw pointers are only for `unsafe` work.** For application data, prefer
  lists, fixed arrays, structs, and `Option<T>`.

The [What Noctivue can't do yet](/docs/reference/gaps) page compares these
gaps with other languages.
