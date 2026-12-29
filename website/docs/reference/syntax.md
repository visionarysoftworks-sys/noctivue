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
    Circle(Float)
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

Pointers, `defer`, and C interop use their own declarations:

```nv
fn write(ptr: *mut Int, value: Int):
    unsafe:
        *ptr = value

fn cleanup():
    defer println("done")

#[repr(C)]
struct Header:
    kind: UInt8
    length: UInt32
    next: *const Header

#[link(name = "kernel32")]
extern "C" fn GetStdHandle(kind: Int) -> Int

extern "C" export fn add(a: Int, b: Int) -> Int:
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
    count = count + 1

loop:
    break

for n in 1..4: println("{n}")  // inline works for ranges and list literals

for item in items:              // a variable iterable needs a block
    println("{item}")

route count:
    0: println("zero")
    x if x < 0: println("negative")
    otherwise: println("many")

return "done"             // inside a function returning String
break                     // inside a loop
continue                  // inside a loop

unsafe:                   // required for deref and foreign calls
    let value = *ptr

defer println("cleanup")  // runs when the current scope exits
```

`match` is a statement, not an expression, and `if` cannot be assigned to a
variable yet. See [What Noctivue can't do yet](/docs/reference/gaps).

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

`if` and `match` are not expressions; put them at the end of a function to
produce a return value, or assign inside branches/arms.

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

Assignment is a statement, not an operator in that expression ladder.
`+=`, `-=`, `*=`, `/=`, and `%=` update the current value; `+=` also supports
string concatenation. Compound bitwise assignments (`|=`, `&=`, `^=`, `<<=`,
`>>=`) are not accepted today.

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
Option<Int>                 // Some(Int) or None
Result<Int, String>         // Ok(Int) or Err(String)
(Int) -> Int                // function type
*const Int                  // read-only raw pointer
*mut Int                    // mutable raw pointer
Adder                       // trait as a parameter type
```

Annotate generics with `<T>` and bounds with `<T: Trait>`:

```nv
struct Box<T>:
    value: T

trait Adder:
    fn add(n: Int) -> Int

fn bump<T: Adder>(a: T) -> Int:
    a.add(1)
```

Annotations are optional when the value determines the type:

```nv
let count = 3
let ratio: Float = 0.5
let empty: [Int] = []
let fixed: [Int; 3] = [1, 2, 3]
let pair: (Int, String) = (1, "a")
let maybe: Option<String> = None
let raw: *const Int = null
```

`const` and `static` declarations always need a type annotation. `null` is
assignable to raw pointer types only; use `Option<T>` for optional values.

## Blocks and density

A function expression can be minimal:

```nv
main(): println("minimal")
```

A helper can be compact while `main` expands for room:

```nv
fn double(n: Int) -> Int: n * 2

main():
    let value = 21
    println("{double(value)}")
```

Braces express the same block as indentation, and semicolons let a short block
sit on one line:

```nv
main(): { println("a"); println("b") }
```

| Construct | Inline body | Indented block | Braces |
|---|---|---|---|
| Function | yes | yes | yes |
| `if` / `else` | yes | yes | yes |
| `while` | yes | yes | yes |
| `for` | ranges and list literals only | yes | yes |
| `match` arm | expression | yes | — |

`match` is a statement, not an expression. `if` cannot be assigned to a
variable. An inline `if`, `while`, or `for` body after a condition or iterable
ending in a bare name needs care: parenthesize the condition for `if`/`while`,
or use an indented block for `for`.

## Keywords

These words are used by syntax you can write today:

```
as        break     const     continue  defer     else
enum      export    extern    false     fn        for
if        impl      import    in        let       loop
match     null      return    static    struct    trait
true      unsafe    var       while
```

`true`, `false`, and `null` are literals.

The lexer also reserves words for features outside the working surface today,
including `actor`, `async`, `await`, `borrow`, `derive`, `macro`, `managed`,
`native`, `operator`, `owned`, `protocol`, `reflect`, `spawn`, `task`, `type`,
`unowned`, `use`, `weak`, `where`, and `yield`. Do not use them in ordinary
programs; [What Noctivue can't do yet](/docs/reference/gaps) explains the gaps.

## Built-in functions and operations

| Name | Purpose |
|---|---|
| `print(text)` | write one string without a newline |
| `println(text)` | write one string and a newline |
| `assert(condition, message)` | fail the run if the condition is false |
| `sizeof(expr)` | byte size of the expression's type |
| `alignof(expr)` | alignment of the expression's type |
| `list.length` | number of elements in a list |
| `list.push(value)` | append to a list declared with `var` |
| `string.length` | UTF-8 byte length of a string |

`print` and `println` take exactly one string argument in this build; use
interpolation to combine values. List `.map`, `.filter`, and `.sort` are not
usable yet, and strings have no methods yet; see
[What Noctivue can't do yet](/docs/reference/gaps).
