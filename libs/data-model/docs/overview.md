# data-model design notes

## One tree, many formats

Every serialization format - text or binary, schema-driven or not - reduces
to the same eight dynamic kinds: null, bool, int, float, text, bytes, array,
object. Format packages that each declare their own enum duplicate the
accessors, equality, merge and validation logic eight times. This package is
that model once, so `toml`, `yaml`, `xml`, `csv`, `tsv`, `cbor`, `msgpack` and
`protobuf` only own their syntax and their format-specific rules.

What is deliberately NOT here: parsing, rendering per format, schemas, I/O,
or any dependency on a format package. The tree is the shared vocabulary, not
a framework.

## Ordered objects, and two equalities

The language has no map type, so `Object` is `[Field]`: an ordered list of
`(key, value)` pairs. That preserves document order for free, which format
round-trips need.

Two notions of sameness fall out, and both are wanted:

- `equals` is structural: field order is part of the structure, exactly as it
  is for arrays. It also keeps IEEE float semantics (`-0.0 == 0.0`,
  `NaN != NaN`).
- `canonical` sorts keys and renders one text per semantic document. It is
  the hash/cache-key form, and `canonical_equals` compares those texts.

The two disagree only where they are documented to: reordered objects and
non-finite/zero-sign floats. Picking one equality for everything would lose
either round-trip fidelity or order-independent comparison.

## The float rule is one function

`numeric::float_text` is the only float renderer. `canonical` and
`render_debug` both call it, so they cannot drift. The rules that matter:

- `-0.0` normalizes to `0.0`, matching IEEE equality;
- integral floats keep a `.0`, so `Float(2)` and `Int(2)` never collide in
  canonical text;
- non-finite floats render `inf`, `-inf`, `NaN` and are reported by
  `validate`, because no finite numeric text can represent them.

NaN is detected with `x == x` (false only for NaN) and infinities by
magnitude against the IEEE binary64 maximum - no bitwise operators, which
the language does not guarantee.

## Matches stay close to the enum

Foreign enum variants can only be matched through unqualified names, and the
safest convention in this repository is to keep the fundamental matches next
to the declaration. `value.nv` owns the exhaustive matches (predicates,
accessors, equality); `canonical`, `merge`, `validate` and `inspect` match
only the variants they handle. Any helper used across module boundaries is
`export`ed and documented as INTERNAL, because the linker drops private items
of dependency files.

## Validation is structural, not semantic

`Value` cannot hold a wrong-shaped payload - the type system guarantees
that. What it can hold is semantically odd data: duplicate object keys,
byte elements outside `0..=255`, and non-finite floats. `validate` reports
exactly those, with unambiguous bracket paths (`$["a"][0]["b"]`) rather than
dotted paths that a key containing a dot could make ambiguous.

## Move-only by construction

`Value` is an enum that (through arrays and objects) contains lists, so it is
move-only: no clone, no borrow. Every API consumes its input and returns
fresh data. That is why `as_*` accessors and `get`/`index` take values rather
than references, and why the example rebuilds its document per read.

## Module layout

| Module | Role |
| --- | --- |
| `value` | `Value`, `Field`, constructors, predicates, accessors, views, `equals` |
| `canonical` | deterministic text and stable key sorting |
| `merge` | deep config merge |
| `validate` | invariant report with paths |
| `inspect` | depth, size, typed debug rendering |
| `text` | INTERNAL: char count, quoting, hex |
| `numeric` | INTERNAL: finiteness and the float rule |
| `api` | package identity and capability list |
| `main` | barrel |

## What a later version still needs

- A format-agnostic "convert" layer (`Int` to `Float`, `Text` to `Bytes`)
  with explicit loss rules, if format packages keep asking for it.
- An order-insensitive `equals` variant that keeps IEEE float semantics
  (today `canonical_equals` trades NaN/zero-sign exactness for text).
- Native-backend support for list growth, which currently limits the package
  to interpreter/typecheck verification.
