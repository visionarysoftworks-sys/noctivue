---
title: What Noctivue can't do yet
description: A comparison with other languages — what the current Noctivue build does not support yet, and what to write instead.
sidebar_position: 4
---

# What Noctivue can't do yet

If you arrive from another language, these are the features you may look for
first that the current Noctivue build does not support yet. Each row names the
closest working alternative. Every entry in the "Today" column was checked
against the current build.

For the verified feature ledger, see [Language status](/docs/reference/status).
For the working syntax, see the [syntax cheat sheet](/docs/reference/syntax).

## Bindings and types

| Feature in other languages | Today in Noctivue | Write this instead |
|---|---|---|
| Reassigning a `let` is a compile error | assignment to a `let` is accepted; immutability is a convention | use `var` for values that change |
| Constants inferred without a type (`const N = 3`) | the type annotation is required | `const N: Int = 3` |
| Type aliases (`type Handle = ...`) | `type` is reserved and rejected at top level | write the type out, or wrap it in a struct |
| Tuple destructuring (`let (a, b) = pair`) | rejected | bind the tuple and read `pair.0`, `pair.1` |
| `null` for any reference or object | `null` is a raw-pointer literal only | use `Option<T>` with `??` or `match` |
| Truthy and falsy values | conditions must be `Bool`; there is no truthiness | compare explicitly or use `match` |

## Strings

| Feature in other languages | Today in Noctivue | Write this instead |
|---|---|---|
| String methods (`contains`, `to_uppercase`, `starts_with`, …) | accepted by the checker, but fail at run time (`undefined name String.contains`, etc.) | concatenation, equality, indexing, interpolation, or a helper function |
| Slicing and substrings (`word[1..3]`) | fails at run time with `invalid index operation` | index characters individually or write a loop |
| Character-counting `.length` | `.length` counts UTF-8 bytes, while indexing steps by character | treat the value as bytes or keep text ASCII and use `.length` |

## Lists and fixed arrays

| Feature in other languages | Today in Noctivue | Write this instead |
|---|---|---|
| `.map`, `.filter`, `.sort` on lists | accepted by the checker, but fails at run time (`undefined name __list_map__`, etc.) | an explicit `for` loop that builds a new list |
| `.first`, `.last`, `.reduce` | rejected as unknown methods | index using `.length`, or loop over the values |
| `.push` on a `let` list | rejected: `list.push requires a mutable local binding declared with var` | declare the list with `var` |
| `.length` on a fixed array `[T; N]` | rejected; the length is in the type, not a field | iterate directly, pass the fixed size, or measure bytes with `sizeof(xs)` |
| Slicing lists (`values[1..3]`) | fails at run time with `invalid index operation` | index individual elements or loop |
| Fixed arrays in `noct run-vm` | indexing fails with `VM error: type mismatch in list_index` | use `noct run`, the reference interpreter |

## Functions, closures, and generics

| Feature in other languages | Today in Noctivue | Write this instead |
|---|---|---|
| Default parameter values | the declaration parses, but calls must still supply every argument | define a second helper function with fewer parameters |
| Zero-argument closures (`\|\| expr`) | not parsed; `\|\|` is read as boolean or | use a named function |
| Typed closure parameters (`\|x: Int\| ...`) | rejected; closure parameters are untyped | let the call site infer the type, or use a named function |
| Closures sharing mutable state | captures are a snapshot taken when the closure is created | pass state as a parameter and return the update |
| Generic `impl` blocks and dynamic dispatch | generic functions, structs, and bounds work; generic impls and trait objects are not part of the working surface yet | concrete types and traits with a single implementation |

## Structs, enums, and traits

| Feature in other languages | Today in Noctivue | Write this instead |
|---|---|---|
| Struct update spread (`Point { ...p, x: 9 }`) | fails (`undefined name Point.y`) | name every field: `Point { x: 9, y: p.y }` |
| Inherent methods (`impl Counter:`) | methods do not resolve | declare a trait and `impl Trait for Counter`, or write a free function |
| Multiple implementations of the same trait | method calls fail with `trait method ... is ambiguous` | use distinct traits or free functions for each type |
| Trait objects and vtable dispatch | not available; trait calls resolve statically | write generic or concrete functions over one implementation |
| `if let` pattern bindings | conditions must be `Bool`; `if let Some(x) = value:` is rejected | `match`, or `??` for `Option` |
| `if` as an expression (`let x = if ...`) | not supported; `if` is a statement | return from a function with `if`/`else`, or assign inside each branch |
| `match` as an expression (`let x = match ...`) | not supported; `match` is a statement | put `match` at the end of a function, or assign inside block arms |
| Statement arm on one match line (`Ok(v): total = total + v`) | rejected; inline arms are expressions only | indent the arm body as a block |
| Inline `for` over a variable iterable (`for item in items: ...`) | rejected; the inline form only works with ranges and list literals | indent the loop body |

## Pointers and C interop

| Feature in other languages | Today in Noctivue | Write this instead |
|---|---|---|
| Pointer arithmetic | `p + 1` stays at `p`; `p - p` is `0` | index a list or fixed array instead |
| Reliable pointer ↔ integer round trips | casts are unsafe; the interpreter may reject a cast back when the address is not a live pointer in the current scope, while native backends lower address conversions | compare pointers directly with `==` and `!=`; do not rely on cross-backend integer round trips |
| Calling C functions from `noct run` | the interpreter stops: `extern function ... cannot be called by the interpreter` | build a native executable with `noct build` and run it |
| `export extern "C" fn` order | rejected by the parser | write `extern "C" export fn` |

## Integer arithmetic

Integer arithmetic wraps at 64 bits. There are no arbitrary-precision integers
or checked-overflow operators; keep values in range yourself.

## Reserved words without working syntax

The lexer reserves words for features that are not part of the working
surface yet, including `async`, `await`, `yield`, `spawn`, `actor`, `task`,
`macro`, `protocol`, `reflect`, `operator`, `owned`, `borrow`, `managed`,
`weak`, `unowned`, `derive`, `where`, and `use`. Do not use them as names in
ordinary programs.

## Packages and tooling

| Feature in other languages | Today in Noctivue | Write this instead |
|---|---|---|
| Public package registry | pre-launch; local index and store flows exist | declare a `path:` dependency or vendor the package |
| Full documentation generator | `noct doc` emits minimal Markdown from `///` and `//!` comments | write prose alongside signatures |
| Full test framework | tests are ordinary programs using `assert` | put checks in `main` or helper functions |

## Why these gaps are listed

Noctivue's internal specifications are ahead of the interpreter. Teaching a
specification as if it worked would send you debugging the compiler instead of
learning the language. So a feature moves off this page only after it runs in
the build. The [Language status](/docs/reference/status) page records the
verified side of the ledger, and
[reporting a wrong example](/docs/reference/status#reporting-a-wrong-example)
explains how to flag a mismatch.
