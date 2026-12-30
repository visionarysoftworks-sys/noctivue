---
title: Meet Noctivue
description: An introduction to Noctivue, the colon-first language you can write in one line or fully expanded.
slug: /intro
---

# Meet Noctivue

Noctivue is a general-purpose programming language built around a simple
promise: **the same program can be written at different sizes.**

A quick idea gets one line. A public API gets room to breathe. Both are the
same language, the same AST, and the same runtime.

```nv
shift main(): print("Hello, Noctivue!")
```

```nv
derive greeting(name: String) -> String:
    "Hello, {name}!"

shift main():
    let message: greeting("Noctivue")
    println(message)
```

These two programs produce the same output. One is a single action; the other
names each step. Noctivue treats that choice as a style decision, not a
different dialect.

## What the language gives you

- **Colon-first blocks.** A colon opens a block; indentation (or braces)
  expresses hierarchy.
- **Three density levels.** Minimal, compact, and expanded forms exist for the
  constructs where all three make sense.
- **Values you can model with.** Archetypes, states, routes, `Option`, and
  `Result` are part of the core language, alongside lists, fixed arrays,
  tuples, generics, contracts, closures, and explicit unsafe pointers.
- **A small, honest toolchain.** `noct run`, `noct test`, `noct fmt`,
  `noct lint`, `noct build`, and `noct doc`.

## A pre-1.0 language, documented honestly

Noctivue is not finished. The compiler, interpreter, standard library, and
package ecosystem are still being built.

That has one important consequence for these docs: **every example here is
written against behavior that the current implementation supports.** If a feature is
planned but not usable yet, it is not taught as if it worked. The
[Language status](/docs/reference/status) page lists what works and what does
not, and [What Noctivue can't do yet](/docs/reference/gaps) compares the
remaining gaps with other languages and gives a workaround for each one.

The approved language baseline is reflected in the syntax examples and
reference. Check the [Language status](/docs/reference/status) page for
implementation-specific limits.

## How these docs are organized

1. **[Getting started](/docs/start/install)** — build the toolchain, run your
   first file, and create a project.
2. **[Language](/docs/language/writing-styles)** — learn the language from the
   writing styles inward: values, functions, control flow, collections, data
   types, errors, generics, contracts, pointers, statics, and modules.
3. **[Guides](/docs/guides/program-that-grows)** — one program that grows from
   a single line into a small multi-file application.
4. **[Reference](/docs/reference/syntax)** — the cheat sheet, the CLI, the
   current status of the language, and its known gaps.

## Two details that surprise everyone

**`print` does not add a newline.** Use `println` when you want one.

```nv
shift main():
    print("a")
    print("b")
    println("c")
    println("d")
```

Output:

```text
abc
d
```

**`main` is called for you.** Define `shift main():` and run the file; do not call
`main()` yourself inside the file.

Ready? Start with [installing Noctivue](/docs/start/install).
