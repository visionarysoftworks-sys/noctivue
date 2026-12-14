# json-path

Friendly JSON paths - `a.b[0].c` - compiled to tokens, resolved against a JSON
document, with `*` wildcards for a first match and rendering back to text.
Written in pure Noctivue on top of the `json` package.

Priority: **P1**. Domain: Serialization, Schemas & Data Formats.
Placement: official library package (registry).

## API

Import the barrel with `import main` (or a module directly: `path`,
`access`).

### Tokens

```nv
struct PathTokens:
    tokens: [String]
```

Tokens are stored decoded and untyped: a field token is its text, an index
token is its decimal digits, a wildcard is `*`. Resolution decides whether a
token is a key or an index from the value it meets.

| Function | Signature | Result |
| --- | --- | --- |
| `parse_path` | `fn parse_path(text: String) -> Result<PathTokens, String>` | Compile path text. |
| `tokens` | `fn tokens(path: PathTokens) -> [String]` | The token list. |
| `render` | `fn render(path: PathTokens) -> String` | Canonical path text. |
| `root` | `fn root() -> PathTokens` | The empty path. |
| `path_array_index` | `fn path_array_index(token: String) -> Option<Int>` | Index a token denotes, if any. |

### Grammar

- `""` is the document root and yields no tokens.
- A **field** segment is one or more chars other than `.`, `[` and `]`.
  Spaces and non-ASCII text are ordinary field chars. `*` is a field
  segment and marks a wildcard for `first_match`.
- An **index** segment is `[digits]`: decimal, no leading zero, at most 18
  digits. `[*]` is a wildcard too.
- Segments chain: `a.b`, `a[0]`, `a[0].b`, `[0]`, `a[0][1]`.
- After a `]` the next segment needs a `.` or another `[`.

There is no escaping: a field whose name contains `.`, `[` or `]` cannot be
written, and `render` cannot reproduce it.

Errors carry the **character offset** of the problem (0-based):

| Input | Error |
| --- | --- |
| `.a`, `a.` | `empty segment at offset 0` / `... at offset 2` |
| `a..b` | `expected field name at offset 2` |
| `a[0` | `unclosed '[' at offset 1` |
| `a[x]`, `a[]`, `a[01]` | `invalid array index 'x' at offset 1` (etc.) |
| `a]` | `unexpected ']' at offset 1` |
| `a[0]b` | `expected '.' or '[' at offset 4` |

### Resolution

| Function | Signature | Result |
| --- | --- | --- |
| `get` | `fn get(value: Value, path: PathTokens) -> Option<Value>` | Literal resolution. |
| `first_match` | `fn first_match(value: Value, path: PathTokens) -> Option<Value>` | Wildcard-aware resolution. |

`get` treats every token literally: object tokens are keys and array tokens
must be valid indexes, so `*` is an ordinary key (and never an array index).

`first_match` reserves `*` as a wildcard: it matches every child of the value
it meets - object fields in document order, then array items in order, depth
first - and returns the first complete match. Without a `*` it is exactly
`get`. A wildcard on a scalar has no children and misses.

`Value` is move-only: every call consumes the document. Parse again when you
need the same tree twice.

### Rendering

`render` is canonical, not textual-preserving: index-shaped tokens print as
`[n]`, `*` prints as `*` (first) or `.*` (later), and other tokens print as
`.name` (or bare at the front). So `user.0` renders as `user[0]` - the same
tokens, which resolve identically because object lookup tries the key first.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import access
import json::parser
import json::value
import path

match path::parse_path("user.roles[1]"):
    Err(e): println("bad path: " + e)
    Ok(selected):
        match parser::parse("\{\"user\":\{\"roles\":[\"admin\",\"dev\"]\}\}"):
            Err(e): println("bad json: " + e.message)
            Ok(root):
                match access::get(root, selected):
                    Some(found): println(value::stringify(found))
                    None: println("missing")
```

Output of the bundled example:

```
roles[1] = "dev"
first item id = 1
rendered: user[0]
error: expected field name at offset 5
```

## Design notes

- **Tokens are the shared language.** A path and an RFC 6901 pointer compile
  to the same `[String]` shape, so resolution logic is interchangeable.
- **`json_pointer` is not published in this wave.** The token helpers here
  (`path_array_index`, the step in `access`) duplicate its small rules
  locally. When `json-pointer` is published they should be replaced by
  `json_pointer::pointer::array_index` and `json_pointer::access::get`; the
  public API of this package would not change.
- **Wildcards are a resolution mode, not a token type.** `*` stays a plain
  string so `get` can keep treating it literally.

## Package metadata

`api::package_name()` is `json-path`, with `package_domain`,
`package_priority`, `capabilities()` and `capability_count()`.

## Limitations

- **Values are move-only.** `get`/`first_match` consume the document and
  `PathTokens` holds a list.
- **Offsets are character offsets**, not bytes. ASCII documents agree.
- **18-digit index cap.** `Int` is signed 64-bit; the cap keeps parsing
  overflow-free.
- **No escaping in path text.** Field names containing `.`, `[` or `]`
  cannot be expressed.
- **Objects are ordered lists**, not maps: lookup is a linear scan and
  wildcard order follows document order.
- **One flat namespace per compilation.** Helper names are prefixed
  (`path_`, `first_`) to stay unique.
- **A local name shadows a function of the same name.** A binding called
  `index` turns `value::index(...)` into a call on the binding; helpers here
  use `position` instead.

## Tests

    noct test

Three suites: the path grammar and its errors, rendering, and resolution
(`get` plus `first_match` with wildcards) over parsed documents.

## Dependencies

`json: =0.0.1`.
