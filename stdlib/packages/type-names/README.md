# type-names

Canonical naming and classification for the small set of runtime kinds:
the `TypeKind` vocabulary, its stable names, a text-based classifier, and
the `::` qualified-name rules. Pure value data: no I/O, no globals, no
hidden state, and no dependencies beyond the language core.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Type Names").

## No reflection

Noctivue has **no runtime type reflection**: a value does not carry a
queryable type descriptor, so nothing here can inspect a value and report
what it is. The primitives from the blueprint that would require reflection
(`type_name_of(value)`, `field_names(value)`, `variant_names(value)`) are
therefore not implementable and are replaced by the honest text-based
surface below: the caller supplies a type name or type expression as text,
and `kind_of_text` classifies its spelling. The classifier never guesses:
unrecognized text is `Unknown`, not a plausible default.

## Modules

| Module | Responsibility |
| --- | --- |
| `kind` | `TypeKind`; `all_kinds`, `kind_name`, `kind_from_name`, `kind_of_text`, `is_known`, `is_builtin_kind`, `describe` |
| `naming` | `short_name`, `namespace_of`, `qualified_name` |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`text` (character-indexed string helpers) is internal and not re-exported.
`lib/main.nv` is the barrel and re-exports the three public namespaces.

## Public API

Import the barrel (`lib/main.nv`); every item is available flat, and the
module namespaces (`kind`, `naming`, `api`) are re-exported as well.

| Item | Signature | Meaning |
| --- | --- | --- |
| `TypeKind` | enum | `Int`, `Float`, `Bool`, `String`, `Char`, `List`, `Struct`, `Enum`, `Function`, `Unit`, `Unknown` |
| `all_kinds` | `() -> [TypeKind]` | Every kind in declaration order (canonical display order). |
| `kind_name` | `(TypeKind) -> String` | Lowercase stable name: `int`, `float`, `bool`, `string`, `char`, `list`, `struct`, `enum`, `function`, `unit`, `unknown`. |
| `kind_from_name` | `(String) -> Result<TypeKind, String>` | Parse a lowercase stable name. Exact and case-sensitive; unknown input lists the vocabulary. |
| `kind_of_text` | `(String) -> TypeKind` | Classify a type name or type expression by its spelling (see below). |
| `is_known` | `(String) -> Bool` | True when `kind_of_text` recognizes the spelling. A bare user type name is not known. |
| `is_builtin_kind` | `(TypeKind) -> Bool` | True for kinds the language core provides: `Int`, `Float`, `Bool`, `String`, `Char`, `List`, `Function`, `Unit`. False for `Struct`, `Enum`, `Unknown`. |
| `describe` | `(TypeKind) -> String` | One-line human-readable description. |
| `short_name` | `(String) -> String` | Last `::` segment: `"a::b::C"` gives `"C"`; no separator gives the input. |
| `namespace_of` | `(String) -> String` | Everything before the last `::` segment, or `""` when there is none. |
| `qualified_name` | `(String, String) -> Result<String, String>` | Validate and join `namespace::short`. |
| `package_name` / `package_priority` / `capabilities` / `capability_count` | metadata | The contract surface as data. |

## Classification rules

`kind_of_text` trims the probe, then applies these rules in order:

1. An exact kind name (`int`, `list`, ...) is accepted.
2. `Unit` or `()` is `Unit`.
3. Text containing `->`, or starting with `fn `, is `Function`.
4. `[T]` with a non-empty body is `List` (`[]` is not a type).
5. `Int`, `Float`, `Bool`, `String` and `Char` are themselves.
6. `enum ...` is `Enum`; `struct ...` or a `{ ... }` field shape is
   `Struct`.
7. Anything else is `Unknown` - including a bare or qualified user type
   name (`Widget`, `a::b::Widget`) and a generic spelling such as
   `Option<Int>`, because their kind cannot be known from text alone.

## Naming rules

A qualified name is `segment::segment::...::short`. `::` is the only
separator - a dot is field access in this language. `qualified_name` trims
both inputs and validates structure, not semantics: the namespace must be
non-empty with no empty `::` segment and no whitespace; the short name must
be non-empty, a single segment (no `::`) and free of whitespace. Whether
the segments name real modules or types is not checked, because there is no
declaration table at runtime. `short_name("a::")` is `""` (a trailing
separator is not repaired) so callers can detect and reject it.

## Example

```noctivue
import kind
import naming

fn main():
    let probe = "struct Widget"
    let name = kind::kind_name(kind::kind_of_text(probe))
    println(name)                     // struct
    let full = "a::b::C"
    println(naming::short_name(full))  // C
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
[Int] -> int (Int - signed 64-bit integer)
[[Int]] -> list (List - ordered sequence, spelled [T])
[(Int, String) -> Bool] -> function (Function - callable value, spelled (A) -> B)
[struct Widget] -> struct (Struct - named fields declared with struct)
[enum Color] -> enum (Enum - one of a fixed set of variants)
[a::b::Widget] -> unknown (Unknown - not identifiable from the given text)
[] -> unknown (Unknown - not identifiable from the given text)
short_name(a::b::C) = C
namespace_of(a::b::C) = a::b
qualified_name = a::b::C
rejected bad namespace: namespace is not a valid `::`-separated name: a::
```

## Tests

    noct test

Five suites: `kind_test.nv` (vocabulary, order, name round trips, builtin
classification, descriptions), `classify_test.nv` (type spellings,
conservative unknowns, `is_known`), `naming_test.nv` (short/namespace
projection and accepted/rejected joins), `barrel_test.nv` (flat and nested
access through `lib/main.nv`), and `smoke_test.nv` (metadata surface).

## Limitations

- No runtime reflection exists, so there is no `type_name_of(value)`; the
  classifier works on text the caller provides.
- `Struct` and `Enum` are only recognized from declaration text or a field
  shape; a bare user type name is `Unknown` by design.
- `kind_of_text` is a spelling classifier, not a type checker: `[NotAType]`
  is `List` because it is list-shaped.
- `Int` is signed 64-bit and no kind records generics, lifetimes or field
  types; `TypeKind` is a flat vocabulary.
- There is no `const`: shared values are function accessors, as `api.nv`
  shows.
