---
title: Hello, world
description: Write, run, and understand your first Noctivue program.
---

# Hello, world

Create a file named `hello.nv`:

```nv
shift main():
    println("Hello, Noctivue!")
```

Run it:

```bash
noct run hello.nv
```

Output:

```text
Hello, Noctivue!
```

If you built from source and did not add the binary to your PATH, use
`./target/release/noct run hello.nv` instead.

## Reading the program

```nv
shift main():
    println("Hello, Noctivue!")
```

- `main` is a function declaration. The `()` means it takes no parameters.
- The `:` opens the function body.
- The indented line is the body. Noctivue uses indentation to express nesting.
- `println("...")` calls a built-in that prints its argument and a newline.
- `main` is the entry point and runs automatically. You do not call it.

## Three ways to write the same hello

The body of a function can sit on the same line as the colon. This is the
**compact** form:

```nv
derive greeting(name: String) -> String: "Hello, {name}!"

shift main(): println(greeting("Noctivue"))
```

Output:

```text
Hello, Noctivue!
```

For a single call, you can drop the body block entirely and use the **minimal**
form:

```nv
shift main(): print("Hello, Noctivue!")
```

And when the program earns it, write the **expanded** form:

```nv
//! Greet the person running the program.

derive greeting(name: String) -> String:
    "Hello, {name}!"

shift main():
    let reader: "Noctivue"
    let message: greeting(reader)
    println(message)
```

All four programs print the same greeting. The
[writing styles chapter](/docs/language/writing-styles) explains when to use
each one.

## `print` and `println`

`print` writes exactly what you give it. `println` adds a newline. That is the
only difference, and either is a valid choice.

```nv
shift main():
    print("no")
    print("newline")
    println("")
    println("finished")
```

Output:

```text
nonewline
finished
```

**Prefer `println`** when the output is a line of information; it is the safer
default. Reach for `print` when you are building a line in pieces or
deliberately want the next value on the same line.

Both take exactly one string argument in this build, so build the text first
with interpolation.

## Putting values inside strings

Curly braces interpolate an expression into a string:

```nv
shift main():
    let name: "Ada"
    let count: 3
    println("Hello, {name}. You have {count} messages.")
```

Output:

```text
Hello, Ada. You have 3 messages.
```

## Try it

1. Print your own name.
2. Add a second `let` for a favorite number and print both in one sentence.
3. Change `println` to `print` and see how the output changes.
4. Rewrite the whole program in the compact form, then expand it again.

## Next

Create a real project with [your first `noct` project](/docs/start/first-project).
