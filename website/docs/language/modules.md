---
title: Modules
description: Split a Noctivue project into files, and import from your project, the SDK standard library, or an nvpm package.
sidebar_position: 11
---

# Modules

A file is a module. When a program outgrows one file, put code under `lib/` and
`import` it from the entry point.

## Two kinds of import

Noctivue imports come in two categories, and the leading `@` is the whole
difference:

| Form | Where it resolves | Example |
|---|---|---|
| `import @name` | an **SDK-bundled standard library** package; no manifest dependency needed | `import @date` |
| `import name` | a **module in your project**, a vendored package, or a package declared in `nestpkg.nvpm` | `import util` |

Use `@` for the standard library. Everything you write yourself, or install as a
package, is imported without it.

## A two-file project

```text
my-app/
├── lib/
│   ├── main.nv
│   └── util.nv
└── nestpkg.nvpm
```

`lib/util.nv`:

```nv
derive shout(text: String) -> String:
    text + "!"
```

`lib/main.nv`:

```nv
import util

shift main():
    println(util::shout("hi"))
```

Run it from the project root:

```bash
noct run
```

Output:

```text
hi!
```

Top-level declarations are public to importers by default. Use `private` for
module-internal helpers.

## Importing the standard library

A standard library package is imported with `@` and called through its name:

```nv
import @date

shift main():
    route date::parse("2024-02-29"):
        Result.Ok(value: value):
            println(date::render(value))
            println(date::weekday_name(value))
        Result.Err(error: e):
            println(e)
```

Output:

```text
2024-02-29
Thursday
```

No manifest entry is required: `@date` is part of the SDK. The default
namespace is the package name after the `@`, so `import @date` is called as
`date::...`.

Use `as` when you want a different (usually shorter) name:

```nv
import @date as d

shift main():
    println("{d::is_leap_year(2024)}")
```

Output:

```text
true
```

A plain import does **not** reach the standard library packages. In a project
that has no `date` module of its own, `import date` fails with
`cannot resolve imported module \`date\``. Write `import @date`.

## Nested modules

Folders become part of the module path. The last segment is the namespace you
call through:

```text
lib/
├── main.nv
└── math/
    └── ops.nv
```

`lib/math/ops.nv`:

```nv
derive add(a: Int, b: Int) -> Int:
    a + b
```

`lib/main.nv`:

```nv
import math::ops

shift main():
    println("{ops::add(2, 3)}")
```

Output:

```text
5
```

Use `::` to walk the path in `import` and to qualify the call. The module is
named `ops` because that is the file name.

## Public and private declarations

Top-level declarations are public by default, including types and functions.
Use `private` only for helpers that should stay inside their module:

```nv
// lib/shop.nv
state Category:
    Food
    Tool

archetype Item:
    name: String
    price: Int
    category: Category

derive line_total(item: Item, quantity: Int) -> Int:
    item.price * quantity

derive discount(category: Category) -> Int:
    route category:
        Category.Food: 10
        Category.Tool: 0

private derive internal_code(item: Item) -> Int:
    item.price
```

```nv
// lib/main.nv
import shop

shift main():
    let tea: shop::Item(name: "tea", price: 3, category: shop::Category.Food)
    println("{shop::line_total(tea, 5) - shop::discount(tea.category)}")
```

Output:

```text
5
```

The imported declarations are available through the `shop` module namespace;
no `export` marker is required.

## Imports are top-level

Put `import` declarations at the top of the file, before functions and other
declarations:

```nv
import shop
import math::ops

derive helper() -> Int:
    ops::add(1, 2)
```

## Entry point

Only the program's entry file needs `shift main`. Module files expose public
declarations to importers and are not run on their own.

```text
lib/main.nv   -> has shift main()
lib/util.nv   -> provides public functions used by main
```

`noct run` defaults to `lib/main.nv` when no file is given.

## Packages

A `nestpkg.nvpm` manifest describes a package:

```text
package:
    name: my_app
    version: 0.1.0
    description: A small Noctivue project.
```

Dependencies are declared in the same manifest. A dependency can be fetched
from an nvpm index, or point at a local tree:

```text
dependencies:
    some_package: 1.2.0
    ui:
        version: =0.3.0
        path: libs/ui
```

Once a dependency is part of the project, import it by package name:

```nv
import some_package
import ui
```

The resolver looks in the project's `vendor/` tree, the locked package store,
and the manifest's `path:` roots. A `vendor/` tree is the offline escape hatch:
it is committed and reviewed.

Package management is still pre-1.0. `noct add`, `noct fetch`, `noct get`,
`noct check`, `noct audit`, and `noct vendor` exist, but the public registry is
still pre-launch. With a manifest, `noct fetch` resolves the dependency closure
against the signed registry index, verifies and downloads it into the shared
content store, and writes `nestpkg.lock`; `noct get` then only replays the
existing lock. If a package import does not resolve, check that the dependency
is declared and vendored or installed; the [CLI reference](/docs/reference/cli)
lists the commands and the [Language status](/docs/reference/status) page
records what is not ready.

## Next

Keep your code correct with [testing](/docs/language/testing).
