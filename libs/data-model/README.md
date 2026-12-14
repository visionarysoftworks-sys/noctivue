# data-model

One shared dynamic value tree for serialization format packages: the eight
kinds every format needs, constructors, kind predicates, typed accessors,
canonical text, deep merge, validation and structural inspection.

The `toml`, `yaml`, `xml`, `csv`, `tsv`, `cbor`, `msgpack` and `protobuf`
packages depend on this instead of each declaring its own value model. It is
pure Noctivue: no builtin serialization support, no I/O, no global state.

Priority: **P2**. Domain: Serialization, Schemas & Data Formats.
Placement: official library package (registry).

## The tree

```nv
enum Value:
    Null()
    Bool(Bool)
    Int(Int)
    Float(Float)
    Text(String)
    Bytes([Int])
    Array([Value])
    Object([Field])

struct Field:
    key: String
    value: Value
```

The language has no map type, so **an object is an ordered list of
`Field { key, value }`**. Document order is preserved everywhere except
`canonical`, which sorts keys. Unit variants are declared `Null()` and used
bare (`Null`).

**Values are move-only.** Every operation consumes what it inspects and
returns fresh data; build the value again when you need it twice. This is the
one rule that shapes every signature below.

## API

Import the barrel with `import main`, or a module directly (`value`,
`canonical`, `merge`, `validate`, `inspect`, `api`).

### Constructors

| Function | Signature |
| --- | --- |
| `null_value` | `fn null_value() -> Value` |
| `bool_value` | `fn bool_value(b: Bool) -> Value` |
| `int_value` | `fn int_value(n: Int) -> Value` |
| `float_value` | `fn float_value(x: Float) -> Value` |
| `text_value` | `fn text_value(s: String) -> Value` |
| `bytes_value` | `fn bytes_value(items: [Int]) -> Value` |
| `array_value` | `fn array_value(items: [Value]) -> Value` |
| `object_value` | `fn object_value(fields: [Field]) -> Value` |
| `field` | `fn field(key: String, value: Value) -> Field` |

### Kind predicates and typed accessors

| Function | Signature |
| --- | --- |
| `is_null` / `is_bool` / `is_int` / `is_float` / `is_text` / `is_bytes` / `is_array` / `is_object` | `fn is_x(value: Value) -> Bool` |
| `as_int` | `fn as_int(value: Value) -> Result<Int, String>` |
| `as_float` | `fn as_float(value: Value) -> Result<Float, String>` |
| `as_text` | `fn as_text(value: Value) -> Result<String, String>` |
| `as_bytes` | `fn as_bytes(value: Value) -> Result<[Int], String>` |
| `as_array` | `fn as_array(value: Value) -> Result<[Value], String>` |
| `as_object` | `fn as_object(value: Value) -> Result<[Field], String>` |

Accessor errors are named and exact:
`as_<target>: expected <target>, got <actual kind>`, for example
`as_int: expected int, got text`. There is no coercion: `as_float` on an
`Int` is an error, not a conversion.

### Navigation and views

| Function | Signature | Result |
| --- | --- | --- |
| `get` | `fn get(value: Value, key: String) -> Option<Value>` | First object field named `key`; `None` for a miss or a non-object. |
| `index` | `fn index(value: Value, i: Int) -> Option<Value>` | Array element; `None` out of range, negative, or non-array. |
| `entries` | `fn entries(value: Value) -> [Field]` | Object fields in order; `[]` otherwise. |
| `length` | `fn length(value: Value) -> Int` | Array items, object fields, bytes, text chars; 0 for scalars. |
| `is_empty` | `fn is_empty(value: Value) -> Bool` | `length(value) == 0`. |
| `kind_name` | `fn kind_name(value: Value) -> String` | `null`, `bool`, `int`, `float`, `text`, `bytes`, `array`, `object`. |

`length` of text counts `Char` values (code points as the language indexes
them), not UTF-8 bytes.

### Equality

`fn equals(a: Value, b: Value) -> Bool`

- scalars compare their payload;
- bytes and arrays compare element by element, in order;
- objects compare field by field, **order included**: same keys in the same
  document order with equal values;
- different kinds are never equal, so `Int(1)` does not equal `Float(1.0)`.

**Float equality is IEEE 754 `==`**: `-0.0 == 0.0` is true and a NaN is
unequal to everything, itself included. That is the exact rule; there is no
tolerant comparison.

`canonical_equals` is the order-insensitive companion:

| Function | Signature |
| --- | --- |
| `canonical` | `fn canonical(value: Value) -> String` |
| `canonical_equals` | `fn canonical_equals(a: Value, b: Value) -> Bool` |

Two objects with the same fields in a different order are canonical-equal but
not `equals`. That distinction is deliberate: `equals` is structural and
ordered, `canonical` is a semantic rendering for hashing and cache keys.
`canonical_equals` compares renderings, so it also equates `NaN` with `NaN`
and `-0.0` with `0.0`; use `equals` when IEEE float semantics matter.

### Canonical text

`canonical` is one deterministic rendering per value, not JSON:

- `null`, `true`, `false`;
- `Int`: decimal (`42`, `-7`);
- `Float`: the float rule below;
- `Text`: quoted and escaped (`"a\nb"`), ASCII controls as `\u00XX`;
- `Bytes`: `bytes(0a ff)` - lowercase two-digit hex, space separated;
- `Array`: `[` elements separated by `,` `]`, order kept;
- `Object`: `\{` `"key":value` separated by `,` `\}`, keys sorted with
  stable `String` order (UTF-8 byte order, which is code point order).

Sorting is a stable insertion sort, so even a hand-built object with
duplicate keys has one fixed rendering.

### The float rule

One rule, used by `canonical` and `render_debug` alike:

1. A float equal to zero (either sign) renders `0.0`; `-0.0` is normalized
   because IEEE equality already says they are equal.
2. Every other float renders through `"{x}"`, the runtime's shortest
   round-trip decimal form (it may use an exponent for extreme magnitudes).
3. A finite float whose text has no `.`, `e` or `E` gets `.0` appended, so
   `Float(2.0)` is `2.0` and never confused with `Int(2)`.
4. Non-finite floats keep the runtime text: `inf`, `-inf`, `NaN`.

### Merge

`fn merge(base: Value, overrides: Value) -> Value`

Config layering: when both sides are objects, fields merge recursively
(existing keys keep their base position, new override keys are appended in
override order). Everything else is replaced wholesale - arrays are not
merged element by element - and `Null` is an ordinary value that replaces, it
does not delete. With a duplicate base key only the first occurrence is
merged.

### Validation

`fn validate(value: Value) -> [String]`

Every invariant a `Value` can violate, at any depth; `[]` means valid.

- duplicate keys inside one object;
- `Bytes` elements outside `0..=255`;
- non-finite floats (NaN and infinities are representable: `0.0 / 0.0` and
  `1.0 / 0.0`).

Paths start at `$`, object fields add `["quoted key"]`, array elements and
byte positions add `[i]`:

```
$["a"]: duplicate key
$["list"][0]["x"]: duplicate key
$["payload"][2]: byte 300 is outside 0..255
$["ratio"]: non-finite float NaN
```

Keys are quoted with the package's own string renderer, so dots, quotes and
brackets cannot make two paths ambiguous. Problems come in deterministic
depth-first, pre-order, left-to-right order.

### Inspection

| Function | Signature | Result |
| --- | --- | --- |
| `depth_of` | `fn depth_of(value: Value) -> Int` | 0 for a scalar; 1 plus the deepest child otherwise (an empty container is 1). |
| `size_of` | `fn size_of(value: Value) -> Int` | Number of `Value` nodes; object keys are not nodes. |
| `render_debug` | `fn render_debug(value: Value) -> String` | Typed rendering, document order kept. |

`render_debug` tags every scalar so nothing is ambiguous:
`null`, `true`, `int(42)`, `float(2.0)`, `text("hi")`, `bytes(0a ff)`,
`[a, b]`, `\{key: value\}`.

### Package metadata

`api` exposes `package_name`, `package_domain`, `package_priority`,
`capabilities` and `capability_count`.

## Example

A runnable version is in [`examples/minimal.nv`](examples/minimal.nv):

```nv
import canonical
import value

let entry = value::field("ok", value::bool_value(true))
let document = value::object_value([entry])
println(canonical::canonical(document))
```

Run it from the package root:

    noct run examples/minimal.nv

It builds a config tree, reads a field and an array element, merges an
override, validates the document and prints typed debug output.

## Design notes

[`docs/overview.md`](docs/overview.md) explains the layout, why the core
matches live next to the enum, and how `equals`, `canonical` and `validate`
relate.

## Tests

    noct test

Seven suites in `tests/`: the scaffold contract, the barrel surface, the
value operations, canonical text, merge, validation and inspection.

## Limitations

- **Move-only values.** Every operation consumes its input; there is no
  borrow and no clone. Rebuild or re-derive when you need the same tree
  twice.
- **Objects are ordered lists, not maps.** Lookup is a linear scan and
  `equals` treats field order as significant (`canonical` does not).
- **List growth uses `list_append_builtin`.** Functions that accumulate
  lists (`canonical`, `merge`, `validate`, debug rendering) are
  interpreter/typecheck-verified only; native backends do not implement that
  builtin yet (see `docs/LANGUAGE_DISCOVERED_LIMITATIONS.md`).
- **Byte elements are not clamped.** `bytes_value` stores what it is given;
  `validate` reports elements outside `0..=255` and renderings show `??`.
- **Float text comes from the runtime.** The documented rule is exact, but
  cross-backend text is only identical if the backends format floats
  identically; the reference interpreter uses shortest round-trip decimal.
- **One flat namespace per compilation.** Internal helpers are prefixed
  (`canon_`, `merge_`, `validate_`, `debug_`) to stay unique.

## Dependencies

None beyond the language core.
