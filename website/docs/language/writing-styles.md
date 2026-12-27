---
title: One program, three sizes
description: Minimal, compact, and expanded forms — the same Noctivue program at three levels of density.
sidebar_position: 1
---

# One program, three sizes

Noctivue has a feature most languages leave to the formatter: **you can write
the same construct at three levels of density.**

These are not different dialects. Where a construct supports all three, they
produce the same AST and the same behavior.

| Level | Name | Shape | Best for |
|---|---|---|---|
| 1 | **Minimal** | one expression, no block | a single obvious action |
| 2 | **Compact** | `:` followed by a body on the same line | guards, tiny helpers, setup |
| 3 | **Expanded** | `:` followed by an indented block | most real code |

The rest of this page teaches the ladder in order, then shows the same complete
program at every level.

## Level 1 — Minimal

The minimal form is a single expression statement. There is no body block to
open.

```nv
main(): print("Hello, Noctivue!")
```

Output:

```text
Hello, Noctivue!
```

Use it when the whole idea is one call. A minimal form is easy to read *because*
there is nothing else to read.

```nv
main():
    let values = [3, 5, 7]
    print("{values.length} values")
```

The second line is a minimal block in an otherwise expanded function. Mixing
levels is normal.

## Level 2 — Compact

The compact form puts a block body on the same line as the colon.

```nv
fn double(n: Int) -> Int: n * 2

main(): print("{double(21)}")
```

Output:

```text
42
```

Compact bodies are especially good for **guard clauses**:

```nv
fn label(n: Int) -> String:
    if n < 0: return "negative"
    if n == 0: return "zero"
    "positive"

main():
    println(label(-2))
    println(label(0))
    println(label(7))
```

Output:

```text
negative
zero
positive
```

`while` can be compact too:

```nv
main():
    var i = 0
    while i < 3: i = i + 1
    print("i={i}")
```

Output:

```text
i=3
```

### Several statements on one line

A semicolon separates statements that share a line. Semicolons are optional
separators; they do not mean anything else.

```nv
main(): let a = 2; let b = 3; print("{a + b}")
```

Output:

```text
5
```

Use this sparingly. Two tightly related statements can be clearer together.
Five are not.

### A whole compact function

Compact bodies can contain a compact `if`, too. This is the densest the
language gets today:

```nv
fn sign(n: Int) -> String:
    if n < 0: "negative" else: "non-negative"

main():
    println(sign(-2))
    println(sign(4))
```

Output:

```text
negative
non-negative
```

:::note Conditions that end in a name
An inline body parses cleanly when the condition ends in a literal or a
parenthesized expression. Today, `if n < limit: return 0` misreads the colon
after `limit`. Write `if (n < limit): return 0`, or indent the body. The
[gaps page](/docs/reference/gaps) records this limit.
:::

It is legal. It is not always kind to the next reader. The expanded version of
the same function is usually better:

```nv
fn sign(n: Int) -> String:
    if n < 0:
        "negative"
    else:
        "non-negative"
```

## Level 3 — Expanded

The expanded form opens a block with `:` and indents the body:

```nv
fn classify(n: Int) -> String:
    if n < 0:
        "negative"
    else:
        if n == 0:
            "zero"
        else:
            "positive"

main():
    let values = [-4, 0, 9]
    for value in values:
        println("{value}: {classify(value)}")
```

Output:

```text
-4: negative
0: zero
9: positive
```

Expanded code is the default for anything with more than one step. It gives
names room, makes diffs small, and lets a reader scan structure before details.

## The same program at all three levels

Here is a complete program: it builds a greeting and prints it. The three
versions behave identically.

### Minimal

```nv
main(): println("Hello, Noctivue!")
```

### Compact

```nv
fn greeting(name: String) -> String: "Hello, {name}!"

main(): let reader = "Noctivue"; println(greeting(reader))
```

### Expanded

```nv
//! Greet the reader.

fn greeting(name: String) -> String:
    "Hello, {name}!"

main():
    let reader = "Noctivue"
    let message = greeting(reader)
    println(message)
```

Output, all three:

```text
Hello, Noctivue!
```

## Declarations: concise vs explicit

The same size ladder applies to declarations. The `fn` keyword on a function
and the `struct` keyword on a struct are optional; the parser can tell what a
declaration is from its shape.

**Concise declarations:**

```nv
Point:
    x: Int
    y: Int

distance(a: Point, b: Point) -> Int:
    let dx = a.x - b.x
    let dy = a.y - b.y
    dx * dx + dy * dy
```

**Explicit declarations:**

```nv
struct Point:
    x: Int
    y: Int

fn distance(a: Point, b: Point) -> Int:
    let dx = a.x - b.x
    let dy = a.y - b.y
    dx * dx + dy * dy
```

Both programs are valid. Here is the complete program, using the concise
declarations:

```nv
Point:
    x: Int
    y: Int

distance(a: Point, b: Point) -> Int:
    let dx = a.x - b.x
    let dy = a.y - b.y
    dx * dx + dy * dy

main():
    let origin = Point { x: 0, y: 0 }
    let corner = Point { x: 3, y: 4 }
    print("{distance(origin, corner)}")
```

Output:

```text
25
```

The keyword is a readability choice, not a semantic one. A capitalized
name (`Point:`) declares a type; a lowercase name (`distance(...)`) declares a
function.

Behavioral keywords are never optional. `if`, `else`, `for`, `while`, `loop`,
`match`, `return`, `break`, `continue`, `import`, and `export` stay exactly
where they are, because they carry behavior rather than declaration kind.

## Blocks: indentation, braces, semicolons

Indentation is the normal way to express a block:

```nv
main():
    let a = 1
    let b = 2
    print("{a + b}")
```

Braces express the same block. Inside braces, indentation is cosmetic:

```nv
main(): {
    let a = 1
    let b = 2
    print("{a + b}")
}
```

Both print `3`. Braces are useful when a block is short and you want its
boundaries to be explicit, or when indentation would be fragile in a generated
file. They are never required.

Semicolons and braces can shrink a block to one line:

```nv
main(): { print("a"); print("b") }
```

Output:

```text
ab
```

## What supports which form today

Not every construct has every level yet. This is the current support matrix:

| Construct | Minimal | Compact | Expanded | Braces |
|---|---|---|---|---|
| Call statement | yes | — | yes | yes |
| Function body | yes (single expression) | yes | yes | yes |
| `if` / `else` | — | yes | yes | yes |
| `while` | — | yes | yes | yes |
| `for` | — | partial (ranges and literals) | yes | yes |
| `match` | — | arms may be inline expressions | yes | — |
| Block | — | semicolons | indentation | yes |

`for` supports an inline body when the iterable is a range or a list literal:

```nv
main():
    for n in 1..4: print("{n}")
    println("")
```

Output:

```text
123
```

With a variable iterable, keep the indented block; `for item in items: print(item)`
is rejected in the current parser.

The remaining limit to memorize is that **`match` is a statement, not an
expression.** You cannot assign its result to a variable. Put it at the end of
a function and let the arm values become the return value, or print inside each
arm.

```nv
fn label(n: Int) -> String:
    match n:
        0: "zero"
        _: "many"
```

If an arm needs several statements, use an indented block arm. See
[Enums and matching](/docs/language/enums-and-match) and
[What Noctivue can't do yet](/docs/reference/gaps) for the full list.

## Which size should you use?

A good default:

- **Start expanded.** Write the program the way you would explain it.
- **Compress only what is obvious.** A one-line helper is obvious when its name
  already says what it does.
- **Use compact guards** to keep validation near the top of a function.
- **Use minimal calls** for a single action at the end of a block.
- **Avoid multi-statement semicolon lines** unless the statements form one
  thought.
- **Run `noct fmt`.** Formatting is part of the language's style, and the
  formatter can move between compact and expanded forms without changing
  meaning.

The goal is not the fewest characters. The goal is code that fits the thought:
a small idea should look small, and a large idea should have room.

## Next

Now that you know how to shape a program, learn what to put in it:
[values and variables](/docs/language/values-and-variables).
