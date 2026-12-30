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
derive add(a: Int, b: Int) -> Int:
    a + b
```

## Declarations

```nv
// Pure function
derive add(a: Int, b: Int) -> Int:
    a + b

// Effect-capable function
shift announce(message: String):
    println(message)

// Generic function and generic struct
derive identity[Type](x: Type) -> Type:
    x

archetype Box[Type]:
    value: Type

// Product data
archetype Point:
    x: Int
    y: Int

// Closed sum data
state Shape:
    Circle(radius: Float)
    Unknown

// Contract and implementation
contract Adder:
    add(n: Int) -> Int

extend Counter with Adder:
    add(n: Int) -> Int:
        self.value + n

// Constants and statics (type annotation required)
const LIMIT: Int <- 100
static VERSION: Int <- 1
static mut hits: Int <- 0

// Public by default
derive shout(text: String) -> String:
    text + "!"

private derive internal(text: String) -> String:
    text.trim()

// Import a module
import util
import math::ops

// Import an SDK standard library package (no manifest dependency)
import @date
import @date as d
```

Declarations name their role explicitly:

```nv
archetype Point:
    x: Int
    y: Int

derive distance(a: Point, b: Point) -> Int:
    let dx: a.x - b.x
    let dy: a.y - b.y
    dx * dx + dy * dy
```

Pointers, `defer`, and C interop use their own declarations:

```nv
shift write(ptr: *mut Int, value: Int):
    unsafe:
        *ptr: value

shift cleanup():
    defer println("done")

archetype Header:
    layout: C
    kind: UInt8
    length: UInt32
    next: *const Header

ffi:
    GetStdHandle(kind: Int) -> Int
    derive add(a: Int, b: Int) -> Int:
        a + b
```

See [Pointers and unsafe](/docs/language/pointers-and-unsafe),
[Statics, constants, and defer](/docs/language/statics-and-defer), and
[C interop](/docs/language/c-interop).

## Statements

```nv
let name: "Ada"           // inferred immutable binding
let age: Int <- 36        // typed immutable binding
var count: 0              // inferred mutable binding
count: count + 1          // colon update

if count > 0:             // condition must be Bool
    println("positive")

if (count > limit):       // parenthesize a condition ending in a name
    return "over"

if count < 10:            // compact single statement
    println("small")
else:
    if count == 10:
        println("exact")
    else:
        println("large")

while count < 3:
    count: count + 1

loop:
    break

for n in 1..4: println("{n}")  // inline works for ranges and list literals

for item in items:              // a variable iterable needs a block
    println("{item}")

route count:
    0: println("zero")
    x if x < 0: println("negative")
    otherwise: println("many")

derive area(shape: Shape) -> Float:
    route shape:
        Shape.Circle(radius: r): 3.14159 * r * r
        Shape.Unknown: 0.0

return "done"             // inside a function returning String
break                     // inside a loop
continue                  // inside a loop

unsafe:                   // required for deref and foreign calls
    let value: *ptr

defer println("cleanup")  // runs when the current scope exits
```

`route` is an exhaustive, value-producing expression. `if` also produces a
value when all branches return compatible values.

## Expressions

```nv
42                         // Int
3.14                       // Float (Float literal with decimal point)
true                       // Bool
"hello"                    // String
'a'                        // Char
null                       // raw-pointer null

"Hello, {name}!"           // interpolation
"a" + "b"                  // concatenation
values[0]                  // index
point.x                    // field
pair.0                     // tuple field
add(2, 3)                  // call
add(a: 2, b: 3)            // named arguments
1..4                       // range, exclusive
1..=4                      // range, inclusive
maybe ?? fallback          // Option fallback
maybe?                     // Option propagation (None returns early)
result?                    // Result propagation (Err returns early)
\x => x * 2                // closure
\(x, y) => x + y           // multi-parameter closure
values |> map(transform: f) // pipeline call sugar
(1, "a")                   // tuple
value as Float             // cast
a & b                      // bitwise and (also | ^ << >> ~)
&value                     // address-of (*const T)
&mut value                 // mutable address-of (*mut T)
*ptr                       // dereference (inside unsafe)
sizeof(expr)               // byte size of the expression's type
alignof(expr)              // alignment of the expression's type
```

`route` is an exhaustive, value-producing expression. `if` also produces a
value when all branches return compatible values.

## Operators

From highest to lowest binding power:

| Level | Operators |
|---|---|
| 1 | `.` `::` `()` `[]` `?` `as` |
| 2 | unary `-` `!` `~` `&` `&mut` `*` |
| 3 | `*` `/` `%` |
| 4 | `+` `-` |
| 5 | `<<` `>>` |
| 6 | `..` `..=` |
| 7 | `<` `<=` `>` `>=` |
| 8 | `==` `!=` |
| 9 | `&` (bitwise and) |
| 10 | `^` (bitwise xor) |
| 11 | `\|` (bitwise or) |
| 12 | `&&` |
| 13 | `\|\|` |
| 14 | `??` |
| 15 | `|>` |

Assignment is a statement, not an operator in that expression ladder. A
pipeline is left-associative and has the lowest binary precedence; it inserts
the left value as the first argument of the call on its right.

`as` casts bind at the same level as member access. Bitwise operators require
integer operands.

## Types

```nv
Int                         // 64-bit integer
Int8  Int16  Int32  Int64
UInt  UInt8  UInt16  UInt32  UInt64
Float                       // 64-bit float
Float32  Float64
Bool
String
Char
Unit                        // no return value

[Int]                       // list
[Int; 3]                    // fixed-size array
(Int, String)               // tuple
Option[Int]                 // Option.Some(value: Int) or Option.None
Result[Int, String]         // Result.Ok(value: Int) or Result.Err(error: String)
(Int) -> Int                // function type
\(Int, Int) -> Int           // multi-parameter function type
*const Int                  // read-only raw pointer
*mut Int                    // mutable raw pointer
Adder                       // contract as a parameter type
```

Annotate generics with square brackets and inline bounds:

```nv
archetype Box[T]:
    value: T

contract Adder:
    add(self: &Self, n: Int) -> Int

derive bump[T: Adder](a: T) -> Int:
    a.add(1)

derive apply[Input, Output](
    transform: (Input) -> Output,
    value: Input
) -> Output:
    transform(value)
```

Closures use `\parameters => body`; captures are explicit:
`\[capture](parameters) => body`.

Annotations are optional when the value determines the type:

```nv
let count: 3
let ratio: Float <- 0.5
let empty: [Int] <- []
let fixed: [Int; 3] <- [1, 2, 3]
let pair: (Int, String) <- (1, "a")
let maybe: Option[String] <- Option.None
let raw: *const Int <- null
```

`const` may infer its type (`const VERSION: "1.0"`) or state a type and
initializer (`const LIMIT: Int <- 100`). `static` requires a type. `null` is
assignable to raw pointer types only; use `Option[T]` for optional values.

## Blocks and density

A function expression can be minimal:

```nv
shift main(): println("minimal")
```

A helper can be compact while `main` expands for room:

```nv
derive double(n: Int) -> Int: n * 2

shift main():
    let value: 21
    println("{double(value)}")
```

Braces express the same block as indentation, and semicolons let a short block
sit on one line:

```nv
shift main(): { println("a"); println("b") }
```

| Construct | Inline body | Indented block | Braces |
|---|---|---|---|
| Function | yes | yes | yes |
| `if` / `else` | yes | yes | yes |
| `while` | yes | yes | yes |
| `for` | ranges and list literals only | yes | yes |
| `route` row | expression | yes | yes |

`route` requires a final `otherwise` unless its cases are exhaustive. Use
`otherwise` as the final row when no earlier pattern covers every case.

## Keywords

These words are reserved by the core syntax:

```
as        async     await     break     const     continue
else      for       if        import    in        let
loop      null      return    var       while
```

`true`, `false`, and `null` are literals. Contextual role words include
`alias`, `archetype`, `contract`, `extend`, `ffi`, `otherwise`, `private`,
`route`, `shift`, and `state`.

The surface removes `fn`, `struct`, `enum`, `match`, `trait`, `impl`, and
`export`; use the role words above instead. The spelling `derive` remains
globally reserved.

## Built-in functions and operations

| Name | Purpose |
|---|---|
| `print(text)` | write one string without a newline |
| `println(text)` | write one string and a newline |
| `assert(condition, message)` | fail the run if the condition is false |
| `sizeof(expr)` | byte size of the expression's type |
| `alignof(expr)` | alignment of the expression's type |
| `abs(value)` | absolute value |
| `min(a, b)`, `max(a, b)` | smaller or larger numeric value |
| `to_string(value)` | convert a value to a string |
| `to_int(text)`, `to_float(text)` | parse text into an `Option` |
| `panic(message)` | stop execution with a panic |
| `list.length` | number of elements in a list |
| `list.push(value)` | append to a list declared with `var` |
| `string.length` | UTF-8 byte length of a string |

`print` and `println` take exactly one string argument in this build; use
interpolation to combine values. List `.map`, `.filter`, and `.sort` are not
usable yet, and strings have no methods yet; see
[What Noctivue can't do yet](/docs/reference/gaps).
