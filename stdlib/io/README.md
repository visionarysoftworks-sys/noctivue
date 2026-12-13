# io

Pure-first text IO foundation: a buffer, a reader over a `String`, a writer
that accumulates into a `String`, and thin host-stream modules.

## Modules

| Module | Value | Purpose |
| --- | --- | --- |
| `buffer` | `Buffer { text }` | Append-only text accumulator. |
| `reader` | `Reader { source, offset, end }` | Character-indexed cursor over a `String`. |
| `writer` | `Writer { text }` | Text accumulator with a `flush` handoff. |
| `stdin` | none | Reports that host input is unavailable. |
| `stdout` | none | Wraps `io_write` / `io_writeln`. |
| `stderr` | none | Reports that no separate error stream exists. |

Import the module you need and qualify:

```nv
import reader
let r = reader::new("42 apples")
```

Duplicate short names across modules (`contents`, `length`, `clear`, `new`) are
fine when qualified; only an *unqualified* use of a duplicated name is an
error. A file may import all of them.

## API

### `buffer`

| Function | Signature |
| --- | --- |
| `new` | `fn new() -> Buffer` |
| `from_text` | `fn from_text(text: String) -> Buffer` |
| `append` | `fn append(buffer: Buffer, text: String) -> Buffer` |
| `append_line` | `fn append_line(buffer: Buffer, text: String) -> Buffer` |
| `append_char` | `fn append_char(buffer: Buffer, c: Char) -> Buffer` |
| `length` | `fn length(buffer: Buffer) -> Int` (UTF-8 bytes) |
| `char_length` | `fn char_length(buffer: Buffer) -> Int` (`Char` count) |
| `is_empty` | `fn is_empty(buffer: Buffer) -> Bool` |
| `clear` | `fn clear(buffer: Buffer) -> Buffer` |
| `contents` | `fn contents(buffer: Buffer) -> String` |

### `reader`

| Function | Signature | Notes |
| --- | --- | --- |
| `new` | `fn new(source: String) -> Reader` | Caches the character count. |
| `position` | `fn position(reader: Reader) -> Int` | Character index. |
| `remaining` | `fn remaining(reader: Reader) -> Int` | Characters left. |
| `eof` | `fn eof(reader: Reader) -> Bool` | |
| `peek` | `fn peek(reader: Reader) -> Option<Char>` | Does not consume. |
| `read_char` | `fn read_char(reader: Reader) -> CharRead` | |
| `read_line` | `fn read_line(reader: Reader) -> LineRead` | Drops `\n` and CRLF `\r`. |
| `read_word` | `fn read_word(reader: Reader) -> WordRead` | Skips leading whitespace. |
| `read_while` | `fn read_while(reader: Reader, accept: String) -> TextRead` | Consumes chars in `accept`. |
| `read_int` | `fn read_int(reader: Reader) -> IntRead` | `IntRead.value` is `Result<Int, String>`. |

Each read returns a step struct with the payload and the advanced reader:

```nv
var r = reader::new("42 apples")
let step = reader::read_int(r)
r = step.rest
match step.value:
    Ok(n): println("number {n}")
    Err(e): println("not a number: {e}")
```

`read_int` accepts the full `Int` range
(`-9223372036854775808..=9223372036854775807`). A magnitude that does not fit is
an error, never a wrapped value. On error the returned `rest` is the original
reader, unchanged.

### `writer`

| Function | Signature |
| --- | --- |
| `new` | `fn new() -> Writer` |
| `write_text` | `fn write_text(writer: Writer, text: String) -> Writer` |
| `write_line` | `fn write_line(writer: Writer, text: String) -> Writer` |
| `write_all` | `fn write_all(writer: Writer, parts: [String]) -> Writer` |
| `write_char` | `fn write_char(writer: Writer, c: Char) -> Writer` |
| `contents` | `fn contents(writer: Writer) -> String` |
| `length` | `fn length(writer: Writer) -> Int` (UTF-8 bytes) |
| `is_empty` | `fn is_empty(writer: Writer) -> Bool` |
| `clear` | `fn clear(writer: Writer) -> Writer` |
| `flush` | `fn flush(writer: Writer) -> Flush` |

`flush` returns `Flush { contents, writer }`: `contents` is everything written
so far and `writer` is empty. It is pure, so the original writer still holds
its text; "reset" means the returned writer is empty.

### Host streams

- `stdout::stdout_write(text)`, `stdout::stdout_writeln(text)`,
  `stdout::stdout_write_char(c)` call the runtime's `io_write`/`io_writeln`.
- `stdin::stdin_available()` is `false`; `stdin_read_line()` and
  `stdin_read_all()` return `Err`. The runtime has no stdin read builtin, so
  the module reports the limitation instead of inventing a handle.
- `stderr::stderr_available()` is `false`; `stderr_write(text)` and
  `stderr_writeln(text)` return `Err`. Diagnostics share stdout; there is no
  separate error stream, and the module does not silently redirect.

## Ownership and purity

Everything here is a plain value. Structs are passed by value, so `append`,
`write_text` and friends return a new value and never mutate their argument;
reassign the result (`b = buffer::append(b, "x")`). `Buffer`, `Writer` and
`Reader` contain no lists and no enums, so they are copyable. Step structs hold
`Option`/`Result` payloads; assign `step.rest` before matching `step.value` if
a backend ever tightens partial-move checking.

## Errors

Only three operations have an error channel:

- `reader::read_int` → `Err` for no digits or an out-of-range magnitude.
- `stdin::stdin_read_line` / `stdin::stdin_read_all` → always `Err` today.
- `stderr::stderr_write` / `stderr::stderr_writeln` → always `Err` today.

`stdout` writes have no error channel because `io_write`/`io_writeln` do not
expose one; a failed write cannot be observed. All other functions are total.

## Limitations

- **Text, not bytes.** `String` is UTF-8 text; there is no byte type. Binary
  data belongs in `stdlib/byte-order` over `[Int]`.
- **Two length units.** `length` is `String.length` (UTF-8 bytes);
  `char_length` and reader positions count `Char` values. `s[i]` indexes
  characters, so reader positions are character indices.
- **No capacity hint.** `String` exposes no capacity contract, so
  `Buffer`/`Writer` report none rather than inventing a number.
- **No stdin/stderr.** The runtime has one output stream. See above.
- **Linear character counting.** `reader::new` walks the source once to cache
  the character count; there is no O(1) character-count primitive.

## Layout, tests and example

This domain uses a flat layout: modules live at the domain root. Imports
resolve relative to the importing file (then the package `lib/` directory), so
a test inside `tests/` cannot import `buffer`, `reader` or `writer`. The test
files therefore sit beside the modules:

    noct run buffer_test.nv
    noct run reader_test.nv
    noct run writer_test.nv
    noct run roundtrip_test.nv
    noct run host_test.nv

Run them from `stdlib/io`. `noct test` is not used because there is no
`nestpkg.nvpm` here, and none is needed for these tests.

The example is also at the root for the same reason:

    noct run example.nv

It reads a small table with `reader`, formats it with `writer`, and collects
names with `buffer`. See [`examples/README.md`](examples/README.md).

## Dependencies

None beyond the language core and the runtime's `io_write`/`io_writeln`
builtins (used only by `stdout`).
