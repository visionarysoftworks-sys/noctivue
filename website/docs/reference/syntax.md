---
title: Syntax cheat sheet
description: A compact reference for Noctivue declarations, statements, expressions, types, and block forms.
sidebar_position: 1
---

# Syntax cheat sheet

This page is for looking things up. For explanations, follow the
[language chapters](/docs/language/writing-styles).

## Files and comments

- Source files use the `.nv` extension.
- Encoding is UTF-8 **without** a BOM.
- `//` starts a line comment.
- `///` documents the declaration that follows.
- `//!` documents the file and is usually the first line.

```nv
//! Shopping cart utilities.

/// Return the sum of two integers.
fn add(a: Int, b: Int) -> Int:
    a + b
```

## Declarations

```nv
// Function
fn add(a: Int, b: Int) -> Int:
    a + b

// Function with no return value
fn announce(message: String):
    println(message)

// Struct
struct Point:
    x: Int
    y: Int

// Enum with payload and unit variants
enum Shape:
    Circle(Float)
    Unknown

// Export from a module
export fn shout(text: String) -> String:
    text + "!"

// Import a module
import util
import math::ops

// Import an SDK standard library package (no manifest dependency)
import @date
import @date as d
```

`fn` and `struct` are optional in declarations:

```nv
Point:
    x: Int
    y: Int

distance(a: Point, b: Point) -> Int:
    let dx = a.x - b.x
    let dy = a.y - b.y
    dx * dx + dy * dy
```

Prefer the explicit `fn` and `struct` forms in new code.

## Statements

```nv
let name = "Ada"          // binding, intended to stay fixed
var count = 0             // binding, intended to change
count = count + 1         // assignment

if count > 0:             // condition must be Bool
    println("positive")

while count < 3:
    count = count + 1

loop:
    break

for n in 1..4:
    println("{n}")

for item in items:
    println("{item}")

match count:
    0: println("zero")
    _: println("many")

return "done"             // inside a function returning String
break                     // inside a loop
continue                  // inside a loop
```

## Expressions

```nv
42                         // Int
3.14                       // Float
true                       // Bool
"hello"                    // String
'a'                        // Char

"Hello, {name}!"           // interpolation
"a" + "b"                  // concatenation
values[0]                  // index
point.x                    // field
add(2, 3)                  // call
add(a: 2, b: 3)            // named arguments
1..4                       // range, exclusive
1..=4                      // range, inclusive
maybe ?? fallback          // Option fallback
result?                    // Result propagation
|x| x * 2                  // closure
```

## Operators

From highest to lowest binding power:

| Level | Operators |
|---|---|
| 1 | `.` `::` `()` `[]` `?` |
| 2 | unary `-` `!` |
| 3 | `*` `/` `%` |
| 4 | `+` `-` |
| 5 | `..` `..=` |
| 6 | `<` `<=` `>` `>=` |
| 7 | `==` `!=` |
| 8 | `&&` |
| 9 | `\|\|` |
| 10 | `??` |

Assignment is a statement, not an operator in that expression ladder.
`+=`, `-=`, `*=`, `/=`, and `%=` update the current value; `+=` also supports
string concatenation.

## Types

```nv
Int
Float
Bool
String
Char
[Int]                      // list
Option<Int>                // Some(Int) or None
Result<Int, String>        // Ok(Int) or Err(String)
(Int) -> Int               // function type
```

Annotations are optional when the value determines the type:

```nv
let count = 3
let ratio: Float = 0.5
let empty: [Int] = []
let maybe: Option<String> = None
```

## Blocks and density

```nv
main(): println("minimal")

fn double(n: Int) -> Int: n * 2        // compact

main():                                // expanded
    let value = 21
    println("{double(value)}")

main(): {                              // braces
    println("a")
    println("b")
}

main(): { println("a"); println("b") }  // semicolons on one line
```

| Construct | Inline body | Indented block | Braces |
|---|---|---|---|
| Function | yes | yes | yes |
| `if` / `else` | yes | yes | yes |
| `while` | yes | yes | yes |
| `for` | no | yes | yes |
| `match` arm | expression | yes | — |

`match` is a statement, not an expression. `if` cannot be assigned to a
variable.

## Keywords

These words are used by the syntax you can write today:

```
break     continue  else      enum      export
fn        for       if        import    in
let       loop      match     return    struct
var       while
```

`true` and `false` are literals.

The lexer also reserves words for features outside the learning path today,
including `const`, `impl`, `trait`, `async`, `await`, and `state`. Do not use
them in ordinary programs; the [Language status](/docs/reference/status) page
explains what replaces each one.

## Built-in functions

| Name | Purpose |
|---|---|
| `print(text)` | write text without a newline |
| `println(text)` | write text and a newline |
| `assert(condition, message)` | fail the run if the condition is false |

`print` and `println` take exactly one string argument in this build. Use
interpolation to combine values.
