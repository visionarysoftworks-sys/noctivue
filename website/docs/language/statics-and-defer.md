---
title: Statics, constants, and defer
description: Declare typed constants and global statics, mutate static state, and schedule cleanup with defer.
sidebar_position: 16
---

# Statics, constants, and defer

Top-level constants and statics hold values for the whole program. `defer`
schedules a statement to run when the current scope leaves.

## Constants

`const NAME: Type <- expression` declares a fixed value at file scope. Constant
expressions can refer to other constants; a type can be inferred when omitted:

```nv
const BASE: Int <- 4
const DOUBLE: Int <- BASE * 2

shift main():
    println("{BASE} {DOUBLE}")
```

Output:

```text
4 8
```

Forward references are allowed. Initializers must be constant expressions;
ordinary function calls and dependency cycles are rejected.

For example, `const LABEL: "limit"` infers its type from the initializer.

## Statics

`static NAME: Type <- expression` declares a global value. `static mut`
declares mutable global state. Statics require a type annotation, and accessing
`static mut` requires an `unsafe` block.

```nv
const LIMIT: Int <- 3
static mut counter: Int <- 0

shift next() -> Int:
    unsafe:
        counter: counter + 1
        counter

shift main():
    println("{LIMIT} {next()} {next()} {counter}")
```

Output:

```text
3 1 2 2
```

The mutable static persists between calls. Keep the unsafe access narrowly
scoped and synchronize access when required by the platform.

## `defer`

`defer` schedules a statement to run when the current scope exits. Deferred
statements run in reverse order — the last one scheduled runs first — and run
on normal fallthrough, `return`, `break`, and `continue`. Inside a loop, each
iteration's deferred statements run at the end of that iteration.

```nv
shift greet():
    defer println("one")
    defer println("two")
    println("body")

shift main():
    greet()
    for n in 1..3:
        defer println("loop {n}")
        println("in {n}")
```

Output:

```text
body
two
one
in 1
loop 1
in 2
loop 2
```

A deferred statement also runs before a function returns its value:

```nv
shift finish() -> Int:
    defer println("cleanup")
    return 7

shift main():
    println("{finish()}")
```

Output:

```text
cleanup
7
```

Use `defer` for cleanup that must happen on every exit path, such as releasing
a handle or restoring a setting.

## Next

Learn how Noctivue talks to C with [C interop](/docs/language/c-interop).
