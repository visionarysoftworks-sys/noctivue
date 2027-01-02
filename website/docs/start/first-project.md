---
title: Your first project
description: Scaffold a Noctivue project with noct create, then run, test, format, lint, and build it.
---

# Your first project

A single `.nv` file is enough to experiment. A project adds a package manifest,
a library folder, and a test folder.

## Create the project

```bash
noct create hello_app
```

Project names must be **lowercase snake_case**: start with a letter, use
underscores instead of hyphens, and stay under 64 characters. `hello-app` is
rejected; `hello_app` works.

The command creates the directory and prints:

```text
created  .\hello_app (37 files)
run it from the project root: noct run
```

## What was created

The parts you will edit:

```text
hello_app/
├── .gitignore
├── assets/
│   └── app-icons/          # platform icons used by app builds
├── docs/
│   └── overview.md
├── lib/
│   └── main.nv             # the program entry point
├── tests/
│   └── main_test.nv        # a smoke test
├── nestpkg.nvpm            # package manifest
└── README.md
```

The generated `lib/main.nv` is:

```nv
## hello_app — created by `noct create`.

shift main():
    println("Hello from hello_app!")
```

The generated `tests/main_test.nv` is:

```nv
## Smoke test for hello_app (run: noct run tests/main_test.nv or noct test).

derive double(x: Int) -> Int:
    x * 2

shift main():
    assert(double(21) == 42, "double works")
    println("tests ok")
```

## The manifest

`nestpkg.nvpm` describes the package:

```text
package:
    name: hello_app
    version: 0.1.0
    description: Created with `noct create`.
```

`name` and `version` are the important fields today.

## Run it

From inside `hello_app`:

```bash
noct run
```

Output:

```text
Hello from hello_app!
```

When you omit a file, `noct run` looks for `lib/main.nv`.

## Test it

```bash
noct test
```

Output:

```text
tests ok
PASS  tests\main_test.nv

1 passed, 0 failed, 0 skipped
```

`noct test` runs every test file it finds under `tests/`. See
[Testing](/docs/language/testing) for how `assert` works.

## Format and lint

```bash
noct fmt --check lib/main.nv tests/main_test.nv
noct lint
```

`noct fmt --check` reports whether files match the formatter without writing
changes. Run `noct fmt` without `--check` to rewrite files in place. `noct lint`
reports style and correctness warnings. A clean project produces no output from
either command.

## Build a native executable

```bash
noct build
```

The build output ends with the artifact path, for example:

```text
Built ...\hello_app\.noct\artifacts\debug\host\cranelift\executable\hello_app\main.exe (267264 bytes)
copied bundled assets to ...\hello_app\.noct\artifacts\debug\host\cranelift\executable\hello_app\assets
```

The executable is self-contained: it runs without the `noct` toolchain.

## Change the program

Edit `lib/main.nv`:

```nv
## hello_app — a tiny greeting with a name.

derive greeting(name: String) -> String:
    "Hello, {name}!"

shift main():
    let audience: "Noctivue"
    println(greeting(audience))
```

Run it again:

```bash
noct run
```

```text
Hello, Noctivue!
```

## Generate documentation

`noct doc` reads `##` declaration comments. By default it prints the generated
Markdown to the terminal:

```bash
noct doc
```

````text
# Noctivue Documentation

## Component: `main`

```nv
main:
    ...
```

Declared in main.nv.
````

Use `--output` to write a file instead:

```bash
noct doc --output api.md
```

```text
Documentation written to api.md
```

The output is intentionally minimal today. It will grow into the API reference
for the standard library and your packages.

## Next

Now learn the language, starting with the idea that makes Noctivue different:
[one program, three sizes](/docs/language/writing-styles).
