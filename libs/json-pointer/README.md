# json-pointer

RFC 6901 JSON Pointer over a JSON value: parse pointer text into tokens,
render tokens back to text, resolve a pointer against a document and test
whether it exists - written in pure Noctivue on top of the `json` package.

Priority: **P1**. Domain: Serialization, Schemas & Data Formats.
Placement: official library package (registry).

## API

Import the barrel with `import main` (or a module directly: `pointer`,
`access`).

### Tokens

```nv
struct PointerTokens:
    tokens: [String]
```

Tokens are stored **decoded**: no `~0`/`~1` escaping. `render` applies the
escaping when the pointer becomes text again.

| Function | Signature | Result |
| --- | --- | --- |
| `parse` | `fn parse(text: String) -> Result<PointerTokens, String>` | Split and decode RFC 6901 text. |
| `render` | `fn render(tokens: PointerTokens) -> String` | Pointer text; inverse of `parse`. |
| `root` | `fn root() -> PointerTokens` | The empty pointer (`""`). |
| `push` | `fn push(tokens: PointerTokens, token: String) -> PointerTokens` | Append one decoded token. |
| `token_at` | `fn token_at(tokens: PointerTokens, i: Int) -> Option<String>` | Token `i` (0-based), bounds-checked. |
| `token_count` | `fn token_count(tokens: PointerTokens) -> Int` | Number of tokens (0 for root). |
| `array_index` | `fn array_index(token: String) -> Option<Int>` | The array index a token denotes, if any. |

### Parsing rules

- `""` is the document root and yields no tokens.
- Any other text must start with `/`; each segment after a `/` is one token.
- `~1` decodes to `/` and `~0` to `~`, left to right (`/~01` is `~1`).
- Empty tokens are legal: `/` is one empty token, `/a//b` has one in the
  middle.

Errors carry the **character offset** of the offending character (0-based):

| Input | Error |
| --- | --- |
| `foo` | `pointer must be empty or start with '/' at offset 0` |
| `/~` | `invalid pointer: dangling '~' at offset 1` |
| `/~2` | `invalid pointer: unknown escape '~2' at offset 1` |

### Array index rules

A token addresses an array element only when `array_index` accepts it:
decimal digits, **no leading zero** (`0` is fine, `01` is not), at most 18
digits, and not `-` (the RFC's past-the-end marker never addresses an
element) or the empty token. Anything else is `None`, so `get` and `exists`
treat that step as a miss.

### Resolution

| Function | Signature | Result |
| --- | --- | --- |
| `get` | `fn get(value: Value, tokens: PointerTokens) -> Option<Value>` | The selected value, or `None` on a missed step. |
| `exists` | `fn exists(value: Value, tokens: PointerTokens) -> Bool` | `true` when `get` would return `Some`. |

Object tokens are field keys; array tokens must be valid indexes. A scalar
has no children, so any remaining token makes the result `None`.

`Value` is move-only: every call consumes the document. Parse again when you
need the same tree twice.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import access
import json::parser
import json::value
import pointer

match pointer::parse("/tags/1"):
    Err(e): println("bad pointer: " + e)
    Ok(tokens):
        match parser::parse("\{\"tags\":[\"lang\",\"json\"]\}"):
            Err(e): println("bad json: " + e.message)
            Ok(root):
                match access::get(root, tokens):
                    Some(found): println(value::stringify(found))
                    None: println("missing")
```

Output of the bundled example:

```
tags[1] = "json"
meta.stable exists
rendered: /a~1b/~0x
01 is not an array index
error: invalid pointer: unknown escape '~2' at offset 4
```

## Package metadata

`api::package_name()` is `json-pointer`, with `package_domain`,
`package_priority`, `capabilities()` and `capability_count()`.

## Limitations

- **Values are move-only.** `get`/`exists` consume the document and
  `PointerTokens` holds a list, so a pointer is consumed once passed to a
  function.
- **Offsets are character offsets**, not bytes: `text[i]` indexes chars while
  `String.length` counts UTF-8 bytes. ASCII documents agree.
- **18-digit index cap.** `Int` is signed 64-bit; the cap keeps index parsing
  overflow-free. A 19-digit token is treated as "not an index".
- **Objects are ordered lists**, not maps: object lookup is a linear scan in
  document order (`json::value::get` returns the first match).
- **One flat namespace per compilation.** Helper names are prefixed
  (`pointer_`, `access_`) to stay unique.
- **A local name shadows a function of the same name.** A binding called
  `index` turns `value::index(...)` into a call on the binding; helpers here
  use `position` instead.
- **`json_pointer` is not published yet**, so nothing else can depend on it;
  `json-path` duplicates the small token helpers locally.

## Tests

    noct test

Tests cover parsing (root, empty tokens, escapes, non-ASCII offsets), every
error message, rendering round trips, token access, array index rules and
resolution (`get`/`exists`, hits and misses). The `probe*_test.nv` files are
language probes kept from the first implementation attempt.

## Dependencies

`json: =0.0.1`.
