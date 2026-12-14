# type_introspection

Declarative type descriptions that code can inspect. Noctivue has no runtime
reflection, so a `TypeInfo` is plain data a caller builds explicitly - and
every query is a pure function over that data.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Type Introspection").

## Modules

| Module | Responsibility |
| --- | --- |
| `types` | `FieldInfo`, `TypeInfo`; `kind_struct`, `kind_enum`, `type_info`, `with_field`, `with_variant` |
| `query` | `has_field`, `field_type`, `variant_of`, `field_names`, `variant_names`, `is_struct`, `is_enum`, `match_arity` |
| `render` | `describe` |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports all four namespaces.

## Imports

SDK consumers import the built-in package barrel (manifest name
`type_introspection`):

```noctivue
import @type_introspection
```

Inside this package - tests, examples, or a source checkout that puts this
package's `lib/` on the module path - import the modules directly:

```noctivue
import types
import query
import render
```

## API

| Item | Signature | Meaning |
| --- | --- | --- |
| `FieldInfo` | `{ name: String, type_name: String }` | One declared field. |
| `TypeInfo` | `{ name: String, kind: String, fields: [FieldInfo], variants: [String] }` | A declarative type description. |
| `kind_struct` / `kind_enum` | `() -> String` | The conventional kind labels `"struct"` and `"enum"`. |
| `type_info` | `(String, String) -> Result<TypeInfo, String>` | Start an empty description; rejects an empty name or kind. |
| `with_field` | `(TypeInfo, String, String) -> Result<TypeInfo, String>` | Append a field; rejects empty names and duplicates. |
| `with_variant` | `(TypeInfo, String) -> Result<TypeInfo, String>` | Append a variant; rejects an empty name and duplicates. |
| `describe` | `(TypeInfo) -> String` | Canonical one-line rendering. |
| `has_field` | `(TypeInfo, String) -> Bool` | Is a field with this exact name declared? |
| `field_type` | `(TypeInfo, String) -> Option<String>` | Declared type of the first matching field. |
| `variant_of` | `(TypeInfo, String) -> Bool` | Is a variant with this exact name declared? |
| `field_names` | `(TypeInfo) -> [String]` | Field names in declaration order. |
| `variant_names` | `(TypeInfo) -> [String]` | Variant names in declaration order. |
| `is_struct` / `is_enum` | `(TypeInfo) -> Bool` | Is `kind` exactly `"struct"` / `"enum"`? |
| `match_arity` | `(TypeInfo, Int) -> Bool` | Would a match/destructure with this many arms cover the type? |

## Example

```noctivue
import query
import render
import types

fn main():
    match types::type_info("Point", types::kind_struct()):
        Ok(base):
            match types::with_field(base, "x", "Int"):
                Ok(one):
                    let shown = render::describe(one)
                    println(shown)
                    let has_x = query::has_field(one, "x")
                    println("has x: {has_x}")
```

`examples/minimal.nv` is a complete, compiling tour:

    noct run examples/minimal.nv

Its output:

```text
struct Point { x: Int, y: Int }
has x: true
type of y: Int
Point matches 2 fields: true
enum Color { Red, Green, Blue }
Color is an enum: true
has Red: true
Color matches 3 variants: true
duplicate rejected: duplicate field `x` on type `Point`
```

## Semantics

- **Values, not references.** `with_field` and `with_variant` return a fresh
  `TypeInfo`; the input description and its lists are left intact.
- **Order is meaningful.** Fields and variants keep insertion order, and every
  name list (`field_names`, `variant_names`) reports that order.
- **Kinds are labels.** `kind` is a free-form non-empty string. `"struct"` and
  `"enum"` are recognized by `is_struct` / `is_enum`; any other label is
  preserved verbatim so a consumer can model `"union"`, `"alias"`, and so on.
- **Names are exact.** All lookups are case-sensitive string equality.
- **Duplicates are rejected.** Adding a field or variant whose name already
  exists is an `Err`, as is an empty name (and an empty field type).
- **Rendering is canonical.** `describe` prints
  `kind name { member, member }`: fields first as `name: type`, then variants
  as bare names. An empty description renders as `struct Empty { }`.
- **Arity is exact.** `match_arity` is true when the count equals the number
  of matchable members: fields for a struct, variants for an enum, and fields
  plus variants for any other kind. A negative arity never matches.
- **First match wins.** A `TypeInfo` built through the constructors cannot
  contain duplicates, but a hand-written literal can; `field_type` returns the
  first field with that name.

## Tests

    noct test

Five suites: constructor ordering/purity/duplicate rejection
(`types_test`), membership/lookup/names/kind predicates/arity
(`query_test`), the exact render format (`render_test`), flat and namespaced
barrel access (`barrel_test`), and the metadata surface (`smoke_test`).

## Limitations

- There is no reflection: nothing derives a `TypeInfo` from a value or from a
  declared type. Callers build descriptions by hand.
- Variants are names only - no payload fields, discriminants, or per-variant
  data are modeled.
- `TypeInfo` has no generic parameters, no module/qualified name, and no
  layout or size information.
- `kind` is not validated against a closed set, so a typo like `"sturct"` is
  accepted and simply fails `is_struct`.
- Appending rebuilds the list, so building a large description is O(n²) in the
  number of members.
