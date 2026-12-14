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
interpreter rejects it, ignores it, or produces `Unit` where a value should be.
Each row also gives the pattern to use instead.

## Verified working

Everything in this table has been run against the current build.

| Area | What works |
|---|---|
| Bindings | `let`, `var`, reassignment with `=` |
| Types | `Int`, `Float`, `Bool`, `Char`, `String`, `[T]`, `Option<T>`, `Result<T, E>` |
| Annotations | on bindings, parameters, return types, struct fields |
| Literals | integers with `_` separators, floats, booleans, chars, strings |
| Operators | `+ - * / %`, comparisons, `&&`, `||`, `!`, `??`, `?` |
| Ranges | `1..4` (exclusive), `1..=3` (inclusive) |
| Functions | implicit last-expression return, explicit `return`, recursion |
| Calls | positional and named arguments, closures, function values |
| Control flow | `if`/`else`, `while`, `loop`, `break`, `continue` (chained `else if` has a bug; see below) |
| Iteration | `for` over lists and ranges |
| Matching | `match` with payload binding, guards, `_`, inline or block arms |
| Structs | construction, field read, field assignment, structs in lists |
| Enums | payload variants, unit variants |
| Absence and failure | `Some`/`None`, `Ok`/`Err`, `??`, `?` |
| Lists | literals, typed empty list, index get/set, `.length` |
| Strings | concatenation, interpolation, escapes, `.length`, indexing, comparison |
| Blocks | indentation, braces, semicolon-separated statements |
| Declarations | `fn` and `struct` keywords optional; concise and explicit forms |
| Inline bodies | functions, `if`, `while` |
| Modules | `export`, `import`, `import @stdlib`, `as` aliases, nested `a::b` paths |
| Testing | `assert(condition, message)` and `noct test` |
| Toolchain | `run`, `run-vm`, `test`, `fmt`, `lint`, `build`, `create`, `doc` |

## Not ready

These are the gaps a learner is most likely to hit. The docs do not teach them
as if they worked.

| Feature | Current behavior | Write this instead |
|---|---|---|
| `+=`, `-=`, `*=`, `/=`, `%=` | parses, then acts like plain `=`; arithmetic is lost | `x = x + 1` |
| `let` immutability | not enforced; assigning to a `let` is accepted | use `var` for values that change |
| `.map`, `.filter`, `.sort` on lists | placeholders; produce no usable value | an explicit `for` loop |
| List append / `push` | not available | build the list literal you need |
| `.first`, `.last`, `.reduce` | rejected by the checker | index with `.length` and a bounds check |
| String methods (`.contains`, `.to_uppercase`, …) | rejected | concatenation, interpolation, equality, indexing |
| `impl` blocks and `trait` methods | methods do not resolve | free functions taking the value |
| `const` | declared names are not visible | a `let` or a function |
| Default parameter values | rejected; every argument must be supplied | overload with a second function |
| `if let` | rejected | `match` or `??` |
| Inline `if` / `while` after a condition ending in a name | the `:` is read as call sugar | `if (n < limit): ...` or an indented body |
| `else if` followed by a final `else` | the `else` block always runs after the chain | nest the second `if` inside `else` |
| Struct update spread (`...p`) | rejected | name every field |
| `match` as an expression | rejected; `match` is a statement | return from a function or assign inside arms |
| Inline `for` body (`for x in xs: stmt`) | rejected | indent the body |
| `print` / `println` with several arguments | rejected; exactly one string | interpolation: `print("{a} {b}")` |
| Calling `main()` yourself | rejected | define `main():` and let the runner call it |
| Package fetch from a live registry | the third-party registry is pre-launch; local index and store flows exist | declare a `path:` dependency or vendor the package |

A few reserved words (`async`, `await`, `impl`, `trait`, `const`, `state`,
`as`) exist in the grammar or lexer but are not part of the learning path yet.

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
