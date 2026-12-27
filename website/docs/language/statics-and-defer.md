---
title: Statics, constants, and defer
description: Declare typed constants and global statics, mutate static state, and schedule cleanup with defer.
sidebar_position: 16
---

# Statics, constants, and defer

Top-level constants and statics hold values for the whole program. `defer`
schedules a statement to run when the current scope leaves.

## Constants

`const NAME: Type = expression` declares a fixed value at file scope. The type
annotation is required, and constant expressions can refer to other constants:

```nv
const BASE: Int = 4
const DOUBLE: Int = BASE * 2

main():
    println("{BASE} {DOUBLE}")
```

Output:

```text
4 8
```

Forward references are allowed. Initializers must be constant expressions;
ordinary function calls and dependency cycles are rejected.

Writing `const LIMIT = 3` without `: Int` is rejected by the parser today.

## Statics

`static NAME: Type = expression` declares a global value. `static mut`
declares one that functions may update. Both forms require a type annotation.

```nv
const LIMIT: Int = 3
static mut counter: Int = 0

fn next() -> Int:
    counter = counter + 1
    counter

main():
    println("{LIMIT} {next()} {next()} {counter}")
```

Output:

```text
3 1 2 2
```

A `static mut` name is read and written like a variable inside functions; it
does not need `var`. The value persists between calls.

## `defer`

`defer` schedules a statement to run when the current scope exits. Deferred
statements run in reverse order — the last one scheduled runs first — and run
on normal fallthrough, `return`, `break`, and `continue`. Inside a loop, each
iteration's deferred statements run at the end of that iteration.

```nv
fn greet():
    defer println("one")
    defer println("two")
    println("body")

main():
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
fn finish() -> Int:
    defer println("cleanup")
    return 7

main():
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
