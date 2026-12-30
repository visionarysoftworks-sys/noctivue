---
title: Strings
description: Concatenation, interpolation, comparison, length, and indexing for Noctivue strings.
sidebar_position: 7
---

# Strings

A `String` is text in double quotes. Strings are values: you can bind them, pass
them, compare them, and join them.

```nv
shift main():
    let name: "Noctivue"
    let greeting: "Hello, " + name + "!"
    println(greeting)
```

Output:

```text
Hello, Noctivue!
```

## Interpolation

`{expression}` inside a string inserts a value. This is usually clearer than
concatenation:

```nv
shift main():
    let name: "Ada"
    let count: 3
    println("Hello, {name}. You have {count} messages.")
    println("Next year: {count + 1}")
```

Output:

```text
Hello, Ada. You have 3 messages.
Next year: 4
```

Interpolation can contain function calls and comparisons:

```nv
derive double(n: Int) -> Int:
    n * 2

shift main():
    let value: 5
    println("{value} doubled is {double(value)}")
    println("positive: {value > 0}")
```

Output:

```text
5 doubled is 10
positive: true
```

## Escapes

| Escape | Meaning |
|---|---|
| `\n` | newline |
| `\t` | tab |
| `\"` | a double quote inside the string |

```nv
shift main():
    print("line one\nline two\n")
    print("tab\there\n")
    print("she said \"hello\"\n")
```

Output:

```text
line one
line two
tab	here
she said "hello"
```

## Length

`.length` returns the string's length. The current build counts UTF-8 bytes, so
for plain ASCII text the number matches the character count:

```nv
shift main():
    let word: "hello"
    println("{word.length}")
```

Output:

```text
5
```

## Indexing

`text[index]` returns a `Char` and indexes by character:

```nv
shift main():
    let word: "hello"
    println("{word[0]}")
    println("{word[1]}")
    println("{word[4]}")
```

Output:

```text
h
e
o
```

## Comparing strings

`==` and `!=` compare text. Ordering comparisons work too:

```nv
shift main():
    let word: "hello"
    println("{word == "hello"} {word == "world"}")
    println("{"abc" < "abd"}")
```

Output:

```text
true false
true
```

## String methods are not ready

Method calls such as `.to_uppercase()`, `.contains()`, and `.starts_with()` are
not available in the current build; they fail at run time with errors such as
`undefined name String.contains`. Slicing (`word[1..3]`) also fails at run time
with `invalid index operation`. Use concatenation, interpolation, equality,
indexing, and small helper functions:

```nv
derive shout(text: String) -> String:
    text + "!"

shift main():
    println(shout("hello"))
```

Output:

```text
hello!
```

The [What Noctivue can't do yet](/docs/reference/gaps) page lists these gaps
and their workarounds; the [Language status](/docs/reference/status) page tracks
the standard library work.

## Next

Model your own data with [structs](/docs/language/structs).
