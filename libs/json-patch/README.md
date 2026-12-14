# json_patch

RFC 6902 JSON Patch for Noctivue: operations as data, a patch-document
parser with member validation, ordered application over a `json::Value`,
and a human-readable description of each operation - written in pure
Noctivue on top of the `json` package.

Priority: **P2**. Domain: Serialization, Schemas & Data Formats.
Placement: official library package (registry).
Contract: [`docs/JSON_FAMILY_PLAN.md`](../../docs/JSON_FAMILY_PLAN.md).

## API

Import the barrel (`main`) or a module directly (`patch`, `pointer`,
`api`); another package reaches them as `json_patch::patch` and so on.

### Operations

```nv
struct PatchOp:
    op: String                      // add, remove, replace, move, copy, test
    path: String                    // target JSON Pointer
    from: Option<String>            // move and copy only
    value: Option<json::Value>      // add, replace and test only
```

`parse_ops` normalizes: `from` is dropped for every other op and `value` is
dropped for `remove`, `move` and `copy`, so a parsed op carries exactly the
members RFC 6902 defines for it. `value` is an `Option` because a `test`
against `null` needs to distinguish "present and null" from "absent".

### Functions

| Function | Signature | Notes |
| --- | --- | --- |
| `parse_ops` | `fn parse_ops(text: String) -> Result<[PatchOp], String>` | JSON array of operation objects. |
| `apply` | `fn apply(document: json::Value, ops: [PatchOp]) -> Result<json::Value, String>` | Runs in order, stops at the first error. |
| `apply_one` | `fn apply_one(document: json::Value, op: PatchOp) -> Result<json::Value, String>` | One operation. |
| `describe` | `fn describe(op: PatchOp) -> String` | `add /a value 1`, `move /b from /a`, `remove /a`. |

`parse_ops` rejects a document that is not a JSON array, an element that is
not an object, a non-string `op`/`path`/`from`, a missing required member
and an unknown `op` name. Unknown members are ignored, as RFC 6902 allows.

## Operation semantics

| Op | Requires target? | Effect |
| --- | --- | --- |
| `add` | no | Replaces an existing member, creates a missing object member, inserts into an array (`-` or `length` appends). |
| `remove` | yes | Deletes the member/element. The document root cannot be removed. |
| `replace` | yes | Equivalent to remove + add but keeps the object member position. |
| `move` | `from` must exist | Remove at `from`, then add at `path`; may not move into its own child. Moving a pointer to itself is a no-op. |
| `copy` | `from` must exist | Adds a duplicate of the `from` subtree at `path`. |
| `test` | yes | Structural equality; a mismatch is an error. |

`test` compares canonical JSON, so object member order does not matter while
array order does - the RFC 6902 equality rules. Numbers are integers (the
language has one numeric type, a signed 64-bit `Int`).

Every update is immutable: the input tree is consumed and a fresh tree is
returned, never mutated in place. Objects are ordered field lists (the
language has no map type), so a replaced member keeps its position and a new
member is appended.

## Errors

`apply` prefixes the index of the failing operation and `apply_one` names
the operation and path:

```
op 1: add at "/a/b": member "b" does not exist
```

Detail messages cover missing members, out-of-range or invalid array
indices, walking into a scalar, a `test` mismatch (with the expected and
found canonical text), an invalid pointer, and a move into a child.

## Pointer parsing

`pointer` is a local RFC 6901 slice:

| Function | Signature |
| --- | --- |
| `parse` | `fn parse(text: String) -> Result<Pointer, String>` |
| `render` | `fn render(p: Pointer) -> String` |
| `token_count` | `fn token_count(p: Pointer) -> Int` |
| `array_index` | `fn array_index(token: String) -> Option<Int>` |

`json_pointer` (0.0.1) is being built in parallel and is not published yet,
so this package carries its own implementation of the token rules
(`~0`/`~1` decoding, empty tokens, dangling-escape offsets, index rules).
When it is available, `pointer.nv` is deleted in favour of
`json_pointer::pointer`, whose API this mirrors one for one; no other module
needs to change.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import json::parser
import json::value
import patch

match parser::parse("\{\"name\": \"noctivue\", \"tags\": [\"lang\"], \"version\": 1\}"):
    Err(e): println("unexpected parse error: " + e.message)
    Ok(root):
        match patch::parse_ops("[\{\"op\":\"add\",\"path\":\"/tags/-\",\"value\":\"json\"\}]"):
            Err(e): println("bad patch: " + e)
            Ok(ops):
                match patch::apply(root, ops):
                    Err(e): println("patch failed: " + e)
                    Ok(result): println("result: " + value::stringify(result))
```

## Tests

    noct test

Four suites (`tests/*.nv`): the scaffold contract, pointer parsing and
index rules, patch-document validation and normalization, and application
(the RFC 6902 Appendix A examples plus root operations, escapes, ordering,
move rules, structural test and error reporting).

## Limitations

- **Objects are ordered lists, not maps.** Lookup and update are linear
  scans; `add` on an existing member keeps its position.
- **Integers only.** `Int` is the language's only number type, so JSON
  numbers are integers.
- **Move to the same pointer is a no-op** and does not re-check that the
  location exists; every other move validates `from` first.
- **Values are move-only.** Every function consumes its argument; lists of
  values are move-only too.

## Dependencies

`json: =0.0.1` (registry).
