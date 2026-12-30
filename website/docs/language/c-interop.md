---
title: C interop
description: Declare C ABI functions with ffi, configure library linkage, and mark C-layout archetypes.
sidebar_position: 17
---

# C interop

Use an `ffi` block for foreign signatures and C-ABI exports. Foreign calls and
raw-pointer operations require `unsafe`. Configure library linkage in package
or build metadata, not on individual declarations.

## Calling a C function

Declare imported functions inside `ffi`. This example is illustrative; the
library name and search path belong in the package's integration settings:

```nv
ffi:
    GetStdHandle(kind: Int) -> Handle

shift main():
    unsafe:
        let handle: GetStdHandle(-11)
        println("got handle")
```

Foreign calls are unavailable to the interpreter; use a native executable
configured with the target library.

## Exporting a function to C

An implementation declared in `ffi` is exported with the C ABI:

```nv
ffi:
    derive add(a: Int, b: Int) -> Int:
        a + b

shift main():
    unsafe:
        println("{add(2, 3)}")
```

Output:

```text
5
```

## C layout for structs

Use `layout: C` as the first directive in an archetype that crosses the C
boundary, and check its size and alignment with `sizeof` and `alignof`:

```nv
archetype Header:
    layout: C
    kind: UInt8
    length: UInt32
    next: *const Header

shift main():
    let header: Header(kind: 1, length: 16, next: null)
    println("{sizeof(header)} {alignof(header)}")
```

Output on a 64-bit target:

```text
16 8
```

## Current limits

- The interpreter cannot call foreign functions; use `noct build` and run the
  native executable.
- Configure library names and paths in package/build metadata.
- Raw pointers passed to C are still raw pointers: keep the `unsafe` block
  small and verify null and lifetime assumptions yourself.

See [Pointers and unsafe](/docs/language/pointers-and-unsafe) for raw pointer
basics.
