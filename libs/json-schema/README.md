# json-schema

JSON Schema-style validation over the [`json`](../json) package's `Value`:
schema records, keyword compilation with unknown-keyword rejection,
deterministic violation reporting, schema description and type matching -
written in pure Noctivue with `json` as its only dependency.

Priority: **P2**. Domain: Serialization, Schemas & Data Formats.
Placement: official library package (registry).

## Install

```toml
[dependencies]
json = "=0.0.1"
json_schema = "=0.0.1"
```

```nv
import json_schema::main
```

or import a module directly: `json_schema::schema`, `json_schema::validate`,
`json_schema::api`.

## Quick start

```nv
import json::parser
import json::value
import json_schema::schema
import json_schema::validate

fn main():
    let document = "\{\"name\": \"ada\", \"age\": 36\}"
    match parser::parse(document):
        Err(error):
            let detail = error.message
            println("bad json: " + detail)
        Ok(root):
            let contract = "\{\"type\": \"object\", \"required\": [\"name\"], \"properties\": \{\"name\": \{\"type\": \"string\"\}\}\}"
            match parser::parse(contract):
                Err(error):
                    let detail = error.message
                    println("bad schema: " + detail)
                Ok(schema_value):
                    match schema::compile(schema_value):
                        Err(message):
                            println("bad schema: " + message)
                        Ok(s):
                            if validate::is_valid(s, root):
                                println("valid")
                            else:
                                println("invalid")
```

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

## Keywords

A `Schema` records the supported keywords. Every keyword is optional; the
empty schema accepts every JSON value.

| Keyword | Field | Meaning |
| --- | --- | --- |
| `type` | `types: [String]` | Value kind must be one of these. Empty means any. |
| `required` | `required: [String]` | Object must have every named field. |
| `properties` | `properties: [Property]` | Present fields are validated against their sub-schema. |
| `items` | `items: [Schema]` | Array elements are validated against the single stored schema. |
| `minimum` / `maximum` | `minimum` / `maximum: Option<Int>` | Inclusive numeric bounds. |
| `min_length` / `max_length` | `min_length` / `max_length: Option<Int>` | Inclusive string length bounds, in characters. |
| `enum` | `enum_values: [value::Value]` | Value must equal one candidate. |
| `min_items` / `max_items` | `min_items` / `max_items: Option<Int>` | Inclusive array size bounds. |

Type names are `null`, `boolean`, `object`, `array`, `number`, `integer`
and `string`. `json` names the kinds `null`, `bool`, `number`, `string`,
`array` and `object`; `integer` accepts any `number` because the language has
no fractional numbers.

There is no map type in the language, so `properties` is an ordered list of
`Property { key, schema }` and `items` is a zero-or-one list (the optional
slot).

## API

### `schema`

| Function | Signature |
| --- | --- |
| `empty` | `fn empty() -> Schema` |
| `property` | `fn property(key: String, child: Schema) -> Property` |
| `is_type_name` | `fn is_type_name(name: String) -> Bool` |
| `kind_accepts` | `fn kind_accepts(kind: String, name: String) -> Bool` |
| `kind_accepts_list` | `fn kind_accepts_list(types: [String], kind: String) -> Bool` |
| `type_matches` | `fn type_matches(v: value::Value, name: String) -> Bool` |
| `describe_type_list` | `fn describe_type_list(types: [String]) -> String` |
| `describe` | `fn describe(s: Schema) -> String` |
| `with_type` | `fn with_type(s: Schema, name: String) -> Result<Schema, String>` |
| `with_types` | `fn with_types(s: Schema, names: [String]) -> Schema` |
| `of_type` | `fn of_type(name: String) -> Result<Schema, String>` |
| `with_required` / `with_required_list` | append one key / a list of keys |
| `with_property` / `with_properties` | add or replace a property / every property |
| `with_items` | `fn with_items(s: Schema, child: Schema) -> Schema` |
| `with_minimum` / `with_maximum` | set the numeric bounds |
| `with_min_length` / `with_max_length` | set the string length bounds |
| `with_min_items` / `with_max_items` | set the array size bounds |
| `with_enum_value` / `with_enum_values` | allow one / many enum candidates |
| `compile` | `fn compile(schema_value: value::Value) -> Result<Schema, String>` |

`with_type` and `of_type` reject an unknown type name. `compile` is the full
validator for JSON documents: the root must be an object; every keyword must
be known and appear once; each keyword value must have the right JSON kind;
and impossible ranges (a minimum above the maximum, a negative length or item
count) are rejected after all keywords are folded in.

### `validate`

| Function | Signature |
| --- | --- |
| `Violation` | `struct Violation { path: String, keyword: String, message: String }` |
| `violation` | `fn violation(path: String, keyword: String, message: String) -> Violation` |
| `describe_violation` | `fn describe_violation(v: Violation) -> String` |
| `validate` | `fn validate(s: schema::Schema, v: value::Value) -> [Violation]` |
| `is_valid` | `fn is_valid(s: schema::Schema, v: value::Value) -> Bool` |

`validate` reports **every** violation, never stopping at the first. The
order is deterministic, depth-first:

1. at each node: `type`, `enum`, `minimum`, `maximum`, `min_length`,
   `max_length`, `min_items`, `max_items`;
2. then object `required` keys in declaration order;
3. then object `properties` in declaration order, each recursing;
4. then array `items` in element order, each recursing.

Paths are JSONPath-like: `$` is the root, `$.name` a property and `$[0]` an
array element, so `$.users[1].age` names a nested failure.

### `api`

`package_name()` is `json-schema`, with `package_domain()`,
`package_priority()`, `capabilities()` and `capability_count()`.

## Example output

    valid document: true
    violations: 0
    invalid document: 2 violation(s)

      $.name: min_length: string length 1 is below min_length 2
      $.age: minimum: number -3 is below minimum 0
    schema: {type: array, items: {type: integer}}
    42 is integer: true
    compile error: unknown keyword `wat`

## Tests

    noct test

Four suites (`tests/*.nv`): the package contract and capability list,
schema constructors/`describe`/`type_matches`, validation of every keyword
(including nested paths, multiple simultaneous violations, wrong root type
and the empty schema), and schema compilation (valid documents, unknown and
duplicate keywords, malformed keyword values and impossible ranges).

## Limitations

- **A subset of JSON Schema.** `$ref`, `allOf`/`anyOf`/`oneOf`/`not`,
  `additionalProperties`, `patternProperties`, `pattern`, `format`,
  `uniqueItems`, `multipleOf`, `exclusiveMinimum`/`exclusiveMaximum` and
  dependencies are not supported. Unknown keywords are rejected rather than
  ignored.
- **Integers only.** `json` numbers are `Int`, so there are no fractional
  bounds.
- **Object equality is order-sensitive.** `enum` uses `json`'s `equals`,
  which compares object fields in document order; reorder the fields and the
  candidate no longer matches.
- **Values are move-only.** `Schema` contains lists (and `enum` holds JSON
  values), so it is not copyable. Builders return a fresh schema; function
  arguments are borrowed at the call site, so a schema can be passed to
  several calls in a row.
- **Properties are an ordered list, not a map.** Lookup is a linear scan and
  the declaration order is what fixes violation order.
- **Flat namespace.** Imported function names share one namespace with
  locals, so a local binding named like a function shadows it (for example a
  variable named `empty` hides `schema::empty()`). Avoid names that match the
  functions you call.

## Dependencies

`json =0.0.1` (value model, parser, renderer, query helpers and typed
codecs); nothing else.
