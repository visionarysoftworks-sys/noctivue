---
title: Language status
description: What works in the current Noctivue build, what does not, and the workaround for each gap.
sidebar_position: 3
---

# Language status

The version you can run today is **`0.0.1`**. The language is real but not
finished, and these docs only teach behavior that the current build actually
has.

This page is the honest ledger. If a feature is listed as **not ready**, the
interpreter rejects it, ignores it, or fails at run time. Each row also gives
the pattern to use instead. For a side-by-side comparison with other languages,
see [What Noctivue can't do yet](/docs/reference/gaps).

## Verified working

Everything in this table has been run against the current build.

| Area | What works |
|---|---|
| Bindings | `let`, `var`, reassignment with `=`, compound `+= -= *= /= %=` |
| Types | `Int` and sized integers, `Float`/`Float32`, `Bool`, `Char`, `String`, `Unit`, `[T]`, `[T; N]`, tuples `(Int, String)`, `Option<T>`, `Result<T, E>`, function types, `*const T` / `*mut T` |
| Annotations | on bindings, parameters, return types, struct fields, constants, and statics |
| Literals | integers with `_` separators, floats, booleans, chars, strings, `null` for raw pointers, tuples, list and fixed-array literals |
| Operators | `+ - * / %`, comparisons, `&&`, `\|\|`, `!`, bitwise `& \| ^ ~ << >>` on integers, `as` casts |
| Optional and error operators | `??`; `?` on both `Result` and `Option` |
| Ranges | `1..4` (exclusive), `1..=3` (inclusive); inline `for` over ranges |
| Functions | implicit last-expression return, explicit `return`, recursion, positional and named arguments, function values |
| Generics | generic functions and structs with inference; trait bounds such as `<T: Adder>` |
| Closures | `\|x\| ...` closures capture values from the enclosing scope and pass to function-typed parameters |
| Traits | `trait` declarations and `impl Trait for Type` methods called with `.` on a concrete receiver; a trait as a parameter type or bound |
| Control flow | `if`/`elif`/`else`, `while`, `loop`, `break`, `continue`, `for` over ranges, lists, and fixed arrays |
| Matching | `match` with payload binding (including multi-payload variants), guards, `_`, and inline or block arms |
| Structs | construction, field read and assignment, structs in lists, and `#[repr(C)]` layout |
| Enums | payload variants and unit variants |
| Absence and failure | `Some`/`None`, `Ok`/`Err`, `??`, `?` |
| Lists | literals, typed empty list, index get/set, `.length`, and `.push` on `var` lists |
| Fixed arrays | `[T; N]` literal, index get/set, iteration, parameters, and `sizeof(xs)` |
| Tuples | tuple type and literal, return values, `.0`/`.1` and `[0]`/`[1]` access |
| Strings | concatenation, interpolation, escapes, `.length` (UTF-8 bytes), indexing by character, comparison |
| Pointers and `unsafe` | `&x`, `&mut x`, `*ptr` read/write inside `unsafe`, `null` comparisons, `sizeof(expr)` and `alignof(expr)` |
| Statics and `defer` | typed `const`, `static`, `static mut`; `defer` running in reverse order on scope exit, return, `break`, and `continue` |
| C interop | `extern "C" fn`, `#[link(name = "...")]`, `unsafe` foreign calls, and `extern "C" export fn`; foreign calls run in `noct build` executables |
| Blocks | indentation, braces, semicolon-separated statements |
| Declarations | optional `fn` and `struct` keywords; concise and explicit forms |
| Inline bodies | functions, `if`/`while` with conditions that do not end in a bare name, and `for` over ranges or list literals |
| Modules | `export`, `import`, `import @stdlib`, `as` aliases, nested `a::b` paths |
| Testing | `assert(condition, message)` and `noct test` |
| Toolchain | `run`, `run-vm`, `test`, `fmt`, `lint`, `build`, `create`, `doc`, and local package commands |

## Not ready

These are the gaps a learner is most likely to hit. The docs do not teach them
as if they worked.

| Feature | Current behavior | Write this instead |
|---|---|---|
| `let` immutability | not enforced; assigning to a `let` is accepted | use `var` for values that change |
| `.map`, `.filter`, `.sort` on lists | accepted by the checker, but fail at run time with `undefined name __list_map__` and similar | an explicit `for` loop |
| List `.push` | works on `var` lists only; rejected on a `let` list | declare the list with `var` |
| `.first`, `.last`, `.reduce` | rejected as unknown methods | index using `.length` and a bounds check, or loop |
| List and string slicing (`x[1..3]`) | fails at run time with `invalid index operation` | index individual elements or characters |
| String methods (`.contains`, `.to_uppercase`, …) | fail at run time with `undefined name String.contains` and similar | concatenation, interpolation, equality, indexing, helper functions |
| String `.length` vs indexing | `.length` counts UTF-8 bytes while indexing steps by character | keep text ASCII or treat the value as bytes |
| Fixed-array `.length` | rejected; no `length` field on `[T; N]` | use the `N` in the type, iterate, or measure bytes with `sizeof(xs)` |
| Fixed arrays in `noct run-vm` | indexing fails with `VM error: type mismatch in list_index` | use `noct run` |
| Inherent methods (`impl Type:`) | methods do not resolve | declare a trait and `impl Trait for Type`, or a free function |
| Multiple implementations of one trait | trait calls fail with `trait method ... is ambiguous` | distinct traits or free functions for each type |
| Trait objects and dynamic dispatch | not part of the working surface; trait calls resolve statically | concrete or generic functions over the implementing type |
| Default parameter values | declaration parses, but calls must still supply every argument | a second helper function with fewer parameters |
| `if let` and `while let` | conditions must be `Bool`; pattern bindings are rejected | `match`, or `??` for `Option` |
| `if` and `match` as expressions | rejected when assigned to a variable | return from a function or assign inside branches/arms |
| Tuple destructuring (`let (a, b) = pair`) | rejected | bind the tuple and use `pair.0`, `pair.1` |
| Struct update spread (`Point { ...p, x: 9 }`) | fails with `undefined name Point.y` | name every field: `Point { x: 9, y: p.y }` |
| Zero-argument closures (`\|\| expr`) | not parsed; `\|\|` is boolean or | use a named function |
| Typed closure parameters (`\|x: Int\|`) | rejected; closure parameters are untyped | infer from the call site, or use a named function |
| Shared mutable closure captures | captures are a snapshot taken when the closure is created | pass state as a parameter and return the update |
| Generic `impl` blocks | not part of the working surface | concrete `impl Trait for Type` blocks |
| Type aliases (`type Handle = ...`) | `type` is reserved and rejected at top level | write the type out or wrap it in a struct |
| Compound bitwise assignment (`\|=`, `&=`, `^=`, `<<=`, `>>=`) | rejected by the parser | write `flags = flags \| 4` |
| Inline `if`/`while` ending in a bare name | the colon is misread as call sugar | `if (n < limit): ...` or an indented body |
| Inline `for` over a variable iterable | rejected; inline form works for ranges and list literals only | indent the loop body |
| Statement `match` arm on one line | rejected; inline arms are expressions only | indent the arm as a block |
| Pointer arithmetic | `p + 1` stays at `p`; `p - p` is `0` | index a list or fixed array |
| Pointer ↔ integer casts | casts are unsafe; interpreter casts back can fail when the address is not a live pointer in the current interpreter scope, while native backends lower address conversions | compare pointers directly with `==` and `!=`; do not rely on cross-backend integer round trips |
| `null` as a general missing value | `null` is a raw-pointer literal only | `Option<T>` with `??` or `match` |
| Truthy and falsy values | conditions must be `Bool` | compare explicitly or use `match` |
| Foreign C calls under `noct run` | interpreter stops: `extern function ... cannot be called by the interpreter` | `noct build`, then run the executable |
| `export extern "C" fn` order | rejected by the parser | write `extern "C" export fn` |
| `const`/`static` without a type | rejected; annotation is required | add `const LIMIT: Int = 3` |
| `print`/`println` with several arguments | rejected; exactly one string | use interpolation: `print("{a} {b}")` |
| Calling `main()` yourself | rejected | define `main():` and let the runner call it |
| Package fetch from a live registry | the third-party registry is pre-launch; local index and store flows exist | declare a `path:` dependency or vendor the package |

The lexer also reserves words for features that are not part of the working
surface yet, including `actor`, `async`, `await`, `borrow`, `derive`, `macro`,
`managed`, `native`, `operator`, `owned`, `protocol`, `reflect`, `spawn`,
`state`, `task`, `unowned`, `use`, `weak`, `where`, and `yield`. Do not use
them as names in ordinary programs.

## Why the docs follow the implementation

Noctivue's internal specifications are ahead of the interpreter. If these pages
taught the specifications, you would spend your first day debugging the
compiler instead of learning the language.

So the rule is:

1. An example is written only after it has been run.
2. A feature that is planned but not working is described as not working, with
   a workaround.
3. When a gap closes, the page moves the feature from **Not ready** to
   **Verified working**.

That keeps the docs useful at every point in the build, and it makes the status
table a to-do list for the language itself.

## Reporting a wrong example

If a snippet on this site does not behave as shown, it is a documentation bug.
Include the file, the command, and the output you saw when you
[open an issue](https://github.com/visionarysoftworks-sys/noctivue/issues).
