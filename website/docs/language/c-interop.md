---
title: C interop
description: Declare foreign C functions, link system libraries, export functions with C linkage, and mark C-layout structs.
sidebar_position: 17
---

# C interop

Noctivue can declare functions with the C ABI, link a system library, and
export a Noctivue function with C linkage. Foreign calls are `unsafe`, and in
the current build they run only in a native executable built with `noct build`
— the interpreter (`noct run`) stops with `extern function ... cannot be
called by the interpreter`.

## Calling a C function

Declare an imported function with `extern "C" fn`. Attach
`#[link(name = "...")]` to the declaration to link the system library in a
native build. The name is a plain library name, not a path.

```nv
// Not valid with `noct run`; build with `noct build` and run the executable.
#[link(name = "kernel32")]
extern "C" fn GetStdHandle(kind: Int) -> Int

main():
    unsafe:
        let handle = GetStdHandle(-11)
        println("got handle: {handle != 0}")
```

Output:

```text
got handle: true
```

This example was verified on Windows, where `GetStdHandle` comes from
`kernel32`; on another platform, name the system library that provides the
symbol.

Calling the foreign function outside an `unsafe` block is rejected:

```text
call to foreign function `GetStdHandle` requires an unsafe block
```

Build a project with `noct build` from the project root, then run the produced
executable. The executable is self-contained.

## Exporting a function to C

Put `export` after `extern "C"` to export a Noctivue function with C linkage:

```nv
extern "C" export fn add(a: Int, b: Int) -> Int:
    a + b

main():
    println("{add(2, 3)}")
```

Output:

```text
5
```

The order matters: `extern "C" export fn` parses today, while
`export extern "C" fn` does not.

## C layout for structs

Use `#[repr(C)]` on a struct that crosses the C boundary, and check its size
and alignment with `sizeof` and `alignof`:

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

## Current limits

- The interpreter cannot call foreign functions; use `noct build` and run the
  native executable.
- Use a plain library name in `#[link(name = "...")]`, such as `kernel32` in
  the example; richer link metadata is not covered here.
- Raw pointers passed to C are still raw pointers: keep the `unsafe` block
  small and verify null and lifetime assumptions yourself.

See [Pointers and unsafe](/docs/language/pointers-and-unsafe) for raw pointer
basics and [What Noctivue can't do yet](/docs/reference/gaps) for the full gap
list.
