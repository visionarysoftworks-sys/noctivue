---
title: Values and variables
description: Literals, let and var, type annotations, reassignment, and printing values in Noctivue.
sidebar_position: 2
---

# Values and variables

Noctivue has a small set of built-in value types. You can usually let the
compiler infer them, and annotate when the type is part of the point.

## Literals

| Type | Examples | Notes |
|---|---|---|
| `Int` | `42`, `-7`, `1_000_000` | underscores are for readability only |
| `Float` | `3.14`, `-0.5` | a decimal point makes it a float |
| `Bool` | `true`, `false` | conditions must be `Bool` |
| `String` | `"hello"` | double quotes; supports interpolation |
| `Char` | `'a'` | single quotes; exactly one character |

```nv
main():
    let pi: Float = 3.5
    let population: Int = 1_000_000
    let ready: Bool = true
    let initial: Char = 'a'
    println("{pi} {population} {ready} {initial}")
```

Output:

```text
3.5 1000000 true a
```

## Bindings: `let` and `var`

`let` introduces a name you intend to set once. `var` says the value is meant to
change.

```nv
main():
    let name = "Ada"
    var count = 0
    count = count + 1
    count = count + 1
    println("{name} has {count} messages.")
```

Output:

```text
Ada has 2 messages.
```

:::note Current behavior
The current checker does not yet reject assignment to a `let`. Treat that as a
temporary gap, not a feature: use `let` for fixed values and `var` for values
that change, and the code will be ready when the rule tightens.
:::

### No compound assignment yet

Write `count = count + 1`. The `+=` family is in the grammar but is **not usable
in the current build**: it parses, then behaves like plain `=` and silently
loses the arithmetic. This is why the docs never teach `+=`.

```nv
// Do not use today:
count += 1        // behaves like: count = 1

// Write:
count = count + 1
```

The [Language status](/docs/reference/status) page tracks the fix.

## Type annotations

Annotations go after the name with a colon. They are optional when the value
makes the type obvious.

```nv
main():
    let age: Int = 36
    let ratio: Float = 0.5
    let scores: [Int] = [90, 85, 77]
    let nickname: Option<String> = None
    println("{age} {ratio} {scores.length} {nickname ?? "none"}")
```

Output:

```text
36 0.5 3 none
```

The annotation also helps when a literal alone is ambiguous — an empty list, for
example:

```nv
main():
    let empty: [Int] = []
    println("{empty.length}")
```

Output:

```text
0
```

## Changing a value

Assignment uses `=` and targets an existing name, field, or list slot:

```nv
main():
    var total = 10
    total = total + 5
    total = total * 2
    println("{total}")
```

Output:

```text
30
```

Field and index assignment work the same way:

```nv
struct Counter:
    value: Int

main():
    let counter = Counter { value: 0 }
    counter.value = 5
    println("{counter.value}")
```

Output:

```text
5
```

## String interpolation

Inside a double-quoted string, `{expression}` inserts a value:

```nv
main():
    let product = "tea"
    let price = 4
    println("{product} costs {price} units.")
    println("Total: {price * 3}")
```

Output:

```text
tea costs 4 units.
Total: 12
```

Interpolation only happens inside strings. `print` and `println` take exactly
one string argument in the current build, so build the sentence first:

```nv
main():
    let a = 2
    let b = 3
    // print(a, b) is not supported today
    print("{a} and {b}")
```

## Strings are values too

The `+` operator concatenates strings, and comparison operators work on them:

```nv
main():
    let first = "Hello"
    let second = " world"
    let message = first + second
    println(message)
    println("{message == "Hello world"} {message == "Goodbye"}")
```

Output:

```text
Hello world
true false
```

## Naming

Noctivue does not enforce naming, but the project's style guide recommends:

| Kind | Convention | Example |
|---|---|---|
| Types | PascalCase | `Point`, `HttpServer` |
| Functions | snake_case | `calculate_total`, `load_user` |
| Variables | snake_case | `user_count`, `is_active` |
| Constants | SCREAMING_CASE | `MAX_CONNECTIONS` |

## Next

Learn how values combine in [operators](/docs/language/operators).
