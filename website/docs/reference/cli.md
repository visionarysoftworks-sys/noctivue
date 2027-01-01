---
title: CLI reference
description: The noct commands used to run, test, format, lint, document, and build Noctivue code.
sidebar_position: 2
---

# CLI reference

The toolchain is a single binary:

```bash
noct <command> [options]
```

Run `noct --help` to see the current command list. This page documents the
commands used by the learning path.

## Global option

```bash
noct --diagnostics-format=ascii run file.nv
```

`--diagnostics-format` accepts `unicode` (default) or `ascii`. Use `ascii` in
CI logs and terminals that do not render box-drawing characters.

## `noct run`

Run a source file. With no file, run the project's `lib/main.nv`.

```bash
noct run
noct run hello.nv
noct run tests/main_test.nv
```

This uses the Phase 1 interpreter and is the default runner for these docs.
It cannot call foreign C functions; build a native executable with
`noct build` for [C interop](/docs/language/c-interop).

## `noct run-vm`

Run through the NIR virtual machine instead of the Phase 1 interpreter:

```bash
noct run-vm
noct run-vm lib/main.nv
```

Useful when comparing interpreter and VM behavior. For learning the language,
`noct run` is the default. Fixed-array indexing is not implemented in the VM
yet; use `noct run` for programs with `[T; N]` arrays.

## `noct test`

Run every test file under `tests/`:

```bash
noct test
```

Output is one `PASS`/`FAIL` line per file plus a summary:

```text
tests ok
PASS  tests\main_test.nv

1 passed, 0 failed, 0 skipped
```

Tests are ordinary programs using `assert`. See
[Testing](/docs/language/testing).

## `noct build`

Compile the project to a native executable:

```bash
noct build
```

The output ends with the artifact path:

```text
Built ...\.noct\artifacts\debug\host\cranelift\executable\hello_app\main.exe
copied bundled assets to ...\.noct\artifacts\debug\host\cranelift\executable\hello_app\assets
```

The executable does not need the `noct` toolchain at runtime. A native build
is also what makes [foreign C calls](/docs/language/c-interop) usable; the
interpreter used by `noct run` cannot call them.

## `noct create`

Scaffold a project:

```bash
noct create hello_app
```

Creates `lib/main.nv`, `tests/main_test.nv`, `nestpkg.nvpm`, `assets/app-icons/`,
`docs/overview.md`, `.gitignore`, and a README.

Names must be lowercase snake_case (`hello_app`, not `hello-app`), start with a
letter, and be at most 64 characters.

## `noct fmt`

Format source files:

```bash
noct fmt
noct fmt lib/main.nv tests/main_test.nv
noct fmt --check lib/main.nv
```

`--check` reports whether files are already formatted without rewriting them.
Formatting is where compact and expanded representations are normalized.

## `noct lint`

Run the linter:

```bash
noct lint
```

Lint rules are opt-in by design. The missing-documentation rule (`L-003`) ships
disabled by default.

## `noct doc`

Generate Markdown from `##` declaration comments:

```bash
noct doc
noct doc lib/main.nv
noct doc --output api.md
```

Without `--output`, the generated Markdown is printed to the terminal. With
`--output`, it is written to the named file and the command confirms the path.

The generated page is intentionally small today. A typical result:

````text
# Noctivue Documentation

## Component: `main`

```nv
main:
    ...
```

Declared in main.nv.
````

## `noct ast` and `noct diagnostics`

Inspect the parsed tree or emit compiler diagnostics as JSON:

```bash
noct ast --json lib/main.nv
noct diagnostics lib/main.nv
```

These are development tools; you do not need them to learn the language.

## Project and package commands

| Command | What it does today |
|---|---|
| `noct check` | Validate manifest and lockfile metadata without fetching |
| `noct add` | Add a dependency |
| `noct fetch` | Resolve the manifest dependency closure and fetch it into the store |
| `noct audit` | Show dependency trust rows |
| `noct publish` | Publish to the registry (dry run) |
| `noct registry` | Signed registry operations (keys, verify, publish) |
| `noct cxx-shim` | Generate a C-ABI wrapper from a C++ binding JSON file |

`noct fetch` reads `nestpkg.nvpm` (or every member of a workspace), resolves the
full transitive registry closure, downloads and verifies it into the shared
content store, and writes or refreshes `nestpkg.lock` only after every package
verifies. It never edits the manifest. Without `--index`, it uses
`NOCT_REGISTRY_INDEX` when set and otherwise the signed production registry
catalog; a current lock whose packages are already verified works offline.

Package installation and the published registry are still being built. For a
first project, `run`, `test`, `fmt`, `lint`, `doc`, and `build` are the commands
that matter.

## Exit status

A successful run exits `0`. A failed run exits non-zero and prints a diagnostic
docket describing the fault. Use `--diagnostics-format=ascii` if the default
box drawing is hard to read in your terminal.
