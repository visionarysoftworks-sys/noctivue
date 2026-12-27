---
title: Operators
description: Arithmetic, comparison, boolean logic, bitwise operators, casts, ranges, and the operators that combine values.
sidebar_position: 3
---

# Operators

Noctivue's operators will look familiar. The differences are in integer
division, integer-only bitwise operators, and explicit casts with `as`.

## Arithmetic

```nv
main():
    println("7 / 2 = {7 / 2}")
    println("7 % 2 = {7 % 2}")
    println("7.0 / 2.0 = {7.0 / 2.0}")
    println("2 + 3 * 4 = {2 + 3 * 4}")
    println("(2 + 3) * 4 = {(2 + 3) * 4}")
```

Output:

```text
7 / 2 = 3
7 % 2 = 1
7.0 / 2.0 = 3.5
2 + 3 * 4 = 14
(2 + 3) * 4 = 20
```

`/` between two `Int` values is integer division. Use a float when you want a
fractional result.

| Operator | Meaning |
|---|---|
| `+` | addition, string concatenation |
| `-` | subtraction |
| `*` | multiplication |
| `/` | division (integer when both sides are `Int`) |
| `%` | remainder |

## Comparison

```nv
main():
    println("{3 < 5} {3 <= 3} {2 != 2}")
    println("{5 > 4} {5 >= 6} {2 == 2}")
```

Output:

```text
true true false
true false true
```

| Operator | Meaning |
|---|---|
| `==` | equal |
| `!=` | not equal |
| `<` | less than |
| `<=` | less than or equal |
| `>` | greater than |
| `>=` | greater than or equal |

Comparisons return `Bool`. That is what `if` and `while` require.

## Boolean logic

```nv
main():
    println("{true && false}")
    println("{true || false}")
    println("{!false}")
```

Output:

```text
false
true
true
```

| Operator | Meaning |
|---|---|
| `&&` | and |
| `\|\|` | or |
| `!` | not |

Boolean operators take `Bool` operands. For bit manipulation, use the integer
bitwise operators below.

## Bitwise operators

Bitwise operators work on integer values (`Int` and the sized integer types):

```nv
main():
    let a = 12
    let b = 10
    println("{a & b} {a | b} {a ^ b} {~a}")
    println("{1 << 4} {32 >> 2}")
```

Output:

```text
8 14 6 -13
16 8
```

| Operator | Meaning |
|---|---|
| `&` | bitwise and |
| `\|` | bitwise or |
| `^` | bitwise xor |
| `~` | bitwise not (unary) |
| `<<` | shift left |
| `>>` | shift right |

Bitwise operators require integer operands; `true & false` is rejected
(`bitwise operator requires integer operands, found Bool`). Compound bitwise
assignments such as `|=`, `&=`, `^=`, `<<=`, and `>>=` are not accepted by
the parser today; write the full assignment instead:

```nv
main():
    var flags = 1
    flags = flags | 4
    println("{flags}")
```

Output:

```text
5
```

## Casts with `as`

`expr as Type` converts a number or character explicitly:

```nv
main():
    let whole = 7
    let ratio = whole as Float
    let back = 3.9 as Int
    let byte = 300 as UInt8
    let letter = 65 as Char
    let code = 'A' as Int
    println("{ratio} {back} {byte} {letter} {code}")
```

Output:

```text
7 3 44 A 65
```

- Float-to-integer casts truncate toward zero: `3.9 as Int` is `3`, and
  `-3.9 as Int` is `-3`.
- Integer casts keep the low bits of the target width: `300 as UInt8` is
  `44`, and `-1 as UInt8` is `255`.
- `Int` and `Char` convert both ways using Unicode scalar values.

`as` binds tightly, at the same precedence level as member access and calls.
Wrap it in parentheses when you want the cast applied later.

## Ranges

Two range forms exist:

```nv
main():
    for n in 1..4:
        print("{n}")
    println("")
    for n in 1..=3:
        print("{n}")
```

Output:

```text
123
123
```

- `a..b` stops before `b` (exclusive).
- `a..=b` includes `b` (inclusive).

Ranges are used with `for` today. Printing a range directly is not something
these docs teach; iterate it instead.

## Address-of and dereference

`&value` produces a pointer to a value, and `*ptr` reads through a pointer:

```nv
main():
    var x = 5
    unsafe:
        let p: *const Int = &x
        println("{*p}")
```

Output:

```text
5
```

Dereferencing requires an `unsafe` block; taking an address does not. See
[Pointers and unsafe](/docs/language/pointers-and-unsafe).

## Precedence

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

That gives the natural results:

```nv
main():
    println("{1 + 2 * 3}")
    println("{(1 + 2) * 3}")
    println("{1 + 2 == 3}")
    println("{1 << 2 + 1}")
```

Output:

```text
7
9
true
8
```

When in doubt, add parentheses. They cost nothing at runtime and remove the
need to remember a table.

## Optional and error operators

Two operators are covered in their own chapter:

- `??` supplies a fallback for an `Option` value.
- `?` propagates an error or absence from a `Result` or `Option`. On an
  `Option`, `?` returns early with `None` when the value is `None`.

```nv
main():
    let present: Option<Int> = Some(3)
    let missing: Option<Int> = None
    println("{present ?? 0} {missing ?? 0}")
```

Output:

```text
3 0
```

See [Options and results](/docs/language/options-and-results).

## Assignment

Assignment is a statement, not an expression. Compound assignment applies its
operator to the current value:

```nv
main():
    var count = 7
    count += 3
    count /= 2
    println("{count}")
```

Output:

```text
5
```

The supported compound operators are `+=`, `-=`, `*=`, `/=`, and `%=`. `+=`
also concatenates strings. Chained assignment is not supported.

## Next

Group statements into reusable pieces with [functions](/docs/language/functions).
