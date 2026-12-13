# path

Cross-platform lexical path operations: validation, separator-aware
joining, component inspection, extension editing and normalization.

Status: **0.1.0**. Pure `.nv` with no dependencies beyond the language core
and this package's own internal modules. Nothing here touches the
filesystem.

## Public API

Import the barrel (`lib/main.nv`). Every item is available flat, and the
module namespaces `path_core`, `path_ops` and `api` are re-exported too.

| Item | Signature | Meaning |
| --- | --- | --- |
| `Path` | `{ text: String }` | A validated path string. |
| `new` | `(String) -> Result<Path, String>` | Validate and wrap. |
| `is_valid` | `(String) -> Bool` | Non-empty and control-free. |
| `text` / `display` | `(Path) -> String` | The stored spelling. |
| `equals` | `(Path, Path) -> Bool` | Text equality. |
| `validate` | `(Path) -> Result<Path, String>` | Re-check a hand-built value. |
| `join` | `(Path, Path) -> Path` | Append with exactly one separator. |
| `parent` | `(Path) -> Option<Path>` | Directory of the final component. |
| `file_name` | `(Path) -> Option<Path>` | Final component. |
| `stem` | `(Path) -> Option<Path>` | File name without the final extension. |
| `extension` | `(Path) -> Option<String>` | Final extension, no dot. |
| `with_extension` | `(Path, String) -> Result<Path, String>` | Replace the final extension. |
| `is_absolute` / `is_relative` | `(Path) -> Bool` | Root or drive-root test and its negation. |
| `normalize` | `(Path) -> Path` | Lexical `.` / `..` / duplicate-separator cleanup. |
| `components` | `(Path) -> [String]` | Lexical parts. |
| `separator` | `() -> String` | Canonical emitted separator, `/`. |
| `alternate_separator` | `() -> String` | The other accepted input separator, `\`. |
| `package_name` / `package_priority` / `capabilities` / `capability_count` | metadata | The contract surface as data. |

## Validation

A `Path` is a `String` that is non-empty and contains no ASCII control
character (C0 or DEL). Nothing else is rejected: a `Path` is lexical, may
not exist on disk, and may use either separator. The empty string is
rejected because it has no path meaning; a control character cannot be
displayed or round-tripped through a manifest, and NUL cannot reach an OS
path API.

## Separators

`/` and `\` are both accepted on input on every platform. Operations emit
the canonical `/`: `separator()` returns `/` and `alternate_separator()`
returns `\`. The language exposes no compile-time OS fact, so the package
does not pretend to know the host's native separator; consumers that need
a native spelling can translate the canonical one.

## Semantics

- `join(base, child)`: an absolute `child` replaces `base` (the usual
  path-join rule); `child == "."` returns `base`; trailing separators of
  `base` and leading separators of `child` collapse. `join("a//", "b")`
  is `"a/b"`, `join("/", "a")` is `"/a"`, and `join("C:", "a")` is
  `"C:/a"`.
- `parent`: roots and single components have no parent. `"a/b"` -> `"a"`,
  `"/a"` -> `"/"`, `"C:/a"` -> `"C:/"`.
- `file_name`: `None` for a root or a drive-only path. `"a/b.txt"` ->
  `"b.txt"`, `"a/b/"` -> `"b"`.
- `stem` / `extension`: a leading dot is not an extension separator, so
  `.gitignore` has stem `.gitignore` and no extension. `a.tar.gz` has
  stem `a.tar` and extension `gz`; `a.` has extension `""`.
- `with_extension`: the argument is an extension without a required
  leading dot (`md` and `.md` both produce `file.md`); the empty string
  removes the extension. Separators and control characters are rejected,
  as is a root or drive-only path.
- `normalize`: `.` and empty components are dropped and `x/..` collapses.
  For an absolute or drive-rooted path, `..` never rises above the root
  (`/../a` -> `/a`). For a relative path, leading `..` are preserved
  because they carry meaning (`../../a` stays `../../a`). An empty
  relative result becomes `.`; a bare root keeps its spelling.
- `components`: root markers are not components (`/a/b` ->
  `["a", "b"]`), `..` is kept, and a drive prefix is the first part
  (`C:/a` -> `["C:", "a"]`).
- `is_absolute`: a leading separator, or a drive prefix immediately
  followed by a separator. `C:foo` is drive-relative and therefore not
  absolute.

## Usage

```noctivue
import path

fn main():
    match path::new("work/notes.tar.gz"):
        Ok(file):
            let parent = path::parent(file)
            match parent:
                Some(value): println("in {value.text}")
                None: println("no parent")
        Err(e):
            println("bad path: {e}")
```

See `examples/minimal.nv`:

    noct run examples/minimal.nv

## Tests

    noct test

Four suites cover validation, join/parent/name/stem/extension/
with-extension/absolute, normalization and components, and the barrel
surface.

## Limitations

- Purely lexical: no filesystem access, no existence or permission checks.
- Both separators are accepted, but output is always `/`.
- `components` is lexical, so it does not resolve `..`.
- `String.length` counts UTF-8 bytes while indexing counts characters;
  every walk in this package accounts for multi-byte characters, and
  offsets always land on character boundaries.
