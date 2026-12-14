---
title: Install Noctivue
description: Build the noct toolchain from source and verify it runs.
---

# Install Noctivue

Noctivue is distributed as source right now. There is no installer package yet,
so the install is a Rust build.

## What you need

- **Git**
- **Rust stable** with Cargo ([rustup.rs](https://rustup.rs))
- A terminal (PowerShell, Bash, or your shell of choice)

Noctivue builds from source on Windows and Linux; the repository's CI runs on
both. The examples in these docs use `noct`; on Windows the binary is
`noct.exe`.

## Build the toolchain

```bash
git clone https://github.com/visionarysoftworks-sys/noctivue.git
cd noctivue
cargo build --release
```

The build creates the `noct` binary here:

| Platform | Binary |
|---|---|
| Windows | `target\release\noct.exe` |
| macOS / Linux | `target/release/noct` |

A debug build works too (`cargo build`) and is faster to rebuild while hacking
on the compiler. Use `target/debug/noct` in that case.

## Run it

From the repository root:

```bash
./target/release/noct --help
```

On Windows PowerShell:

```powershell
.\target\release\noct.exe --help
```

You should see the command list: `run`, `test`, `build`, `fmt`, `lint`,
`create`, `doc`, and more. The [CLI reference](/docs/reference/cli) explains each
command.

## Put `noct` on your PATH (optional)

If you want to type `noct` from any directory, add the binary to your PATH.

**PowerShell (current session):**

```powershell
$env:Path += ";D:\Projects\Noctivue\target\release"
```

**Bash / Zsh (current session):**

```bash
export PATH="$PATH:$PWD/target/release"
```

For a permanent change, add the same line to your shell profile.

## File encoding matters

Noctivue source files are UTF-8. On Windows, some editors write a **byte-order
mark (BOM)** at the start of UTF-8 files. The lexer rejects it:

```text
error: [E0001] unrecognised character
```

If you see that error on an otherwise normal file, save it as **UTF-8 without
BOM**. VS Code does this by default; Notepad's "UTF-8 with BOM" option does not.

:::tip
The repository includes a VS Code grammar under `editors/vscode` for `.nv` and
`.nvpm` files. It is not published to the marketplace yet, so install it from
the folder if you want syntax highlighting today.
:::

## Next

Write and run your [first program](/docs/start/hello-world).
