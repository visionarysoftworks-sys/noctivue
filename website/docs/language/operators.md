---
title: Operators
description: Arithmetic, comparison, boolean logic, ranges, and the operators that are not ready yet.
sidebar_position: 3
---

# Operators

Noctivue's operators will look familiar. The differences are in integer
division and in what is *not* available yet.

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

## Precedence

The useful summary is: member access and calls bind tightest, then unary
operators, then multiplication and division, then addition and subtraction,
then comparisons, then `&&`, then `||`.

That gives the natural results:

```nv
main():
    println("{1 + 2 * 3}")
    println("{(1 + 2) * 3}")
    println("{1 + 2 == 3}")
```

Output:

```text
7
9
true
```

When in doubt, add parentheses. They cost nothing at runtime and remove the
need to remember a table.

## Optional and error operators

Two operators are covered in their own chapters:

- `??` supplies a fallback for an `Option` value.
- `?` propagates an error from a `Result` value.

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
