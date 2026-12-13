# error-codes

A stable error-code type shared by the compiler, runtime and packages:
canonical spelling, domain classification, checked ranges, overflow-safe
succession, ordering, and a small catalog of real compiler diagnostics.

Status: **0.1.0**. Pure `.nv` with no dependencies beyond the language core
and this package's own internal modules.

## Canonical spelling

A code is `E` followed by exactly four ASCII digits: `E0101`. The spelling is
strict and case-sensitive - no lowercase `e`, no short form (`E101`), no sign,
no spaces. `format` is the exact inverse of `parse` for every valid code.

## Domains and ranges

The numeric field is divided into four reserved thousand-blocks:

| Domain | Range | Producer |
| --- | --- | --- |
| `language` | `E0000` - `E0999` | compiler, language tooling |
| `runtime` | `E1000` - `E1999` | interpreter, native runtime |
| `package` | `E2000` - `E2999` | package manager, registry |
| `user` | `E3000` - `E3999` | applications and user code |

`E4000` - `E9999` are unassigned: well-formed spellings that no domain owns.
`parse` and `from_number` reject them as **unknown domain** instead of
inventing an owner. Numbers below 0 or above 9999 are **out of range**.

The real compiler diagnostics observed so far (`E0001` lexer, `E0101` module
resolution, `E0200` type mismatch, `E0310` borrowck, ...) all start with a
zero digit, so they all belong to `language`. That is what the catalog
indexes.

## Representation

`ErrorCode` stores the parsed pieces rather than the text:

```noctivue
struct ErrorCode:
    domain: String
    number: Int
```

`number` is the **full** four-digit value (`E1001` has number `1001`), so
`number_of` returns exactly what a reader sees and `format` is pure
zero-padding. Keeping the domain alongside it makes `domain_of` and domain
ordering O(1). The pair can still be inconsistent when built as a literal,
which is why `is_valid` exists and `next_in_domain` refuses invalid input.

## Public API

Import the barrel (`lib/main.nv`); every item is available flat, and the
`code`, `domain`, `catalog` and `api` namespaces are re-exported as well.
`digits` is internal.

| Item | Signature | Meaning |
| --- | --- | --- |
| `ErrorCode` | `{ domain: String, number: Int }` | A parsed code. |
| `parse` | `(String) -> Result<ErrorCode, String>` | Strict canonical parser. |
| `from_number` | `(Int) -> Result<ErrorCode, String>` | Checked constructor from the numeric field. |
| `format` | `(ErrorCode) -> String` | Canonical `E` + four digits. |
| `domain_of` / `number_of` | `(ErrorCode) -> String` / `Int` | Field accessors. |
| `is_valid` | `(ErrorCode) -> Bool` | Number reserved **and** domain agrees with it. |
| `is_valid_text` | `(String) -> Bool` | `parse` then `is_valid`. |
| `is_reserved_domain` | `(String) -> Bool` | Exact name test for the four domains. |
| `language_min` / `language_max`, `runtime_min` / `runtime_max`, `package_min` / `package_max`, `user_min` / `user_max` | `() -> Int` | Range bounds. |
| `min_for_name` / `max_for_name` | `(String) -> Int` | Bounds by name, `-1` when unknown. |
| `contains_number` | `(String, Int) -> Bool` | Range membership. |
| `next_in_domain` | `(ErrorCode) -> Result<ErrorCode, String>` | Increment, refusing at the domain maximum. |
| `compare` | `(ErrorCode, ErrorCode) -> Int` | Domain rank, then number; `-1`, `0`, `1`. |
| `equals` | `(ErrorCode, ErrorCode) -> Bool` | `compare == 0`. |
| `known_examples` / `known_count` | `() -> [String]` / `Int` | Catalogued compiler codes. |
| `lookup_name` / `lookup_name_text` | `(ErrorCode) -> Option<String>` / `(String) -> Option<String>` | Human-readable name, or `None`. |

## Known compiler diagnostics

The catalog is a curated set, not the full compiler code space:

| Code | Meaning |
| --- | --- |
| `E0001` | lexer: invalid token |
| `E0002` | lexer: mixed tabs and spaces in indentation |
| `E0003` | lexer: dedent does not match an enclosing level |
| `E0010` | resolver: dependency cycle |
| `E0101` | modules: cannot resolve imported module |
| `E0200` | typecheck: type mismatch |
| `E0201` | typecheck: unknown identifier |
| `E0203` | typecheck: `?` applied to a non-Result/Option |
| `E0205` | typecheck: break/continue outside a loop |
| `E0310` | borrowck: use after move |

## Usage

```noctivue
import error_codes

fn main():
    match error_codes::parse("E0200"):
        Ok(code):
            let shown = error_codes::format(code)
            let domain = error_codes::domain_of(code)
            println("{shown} belongs to {domain}")
        Err(e):
            println("bad code: {e}")
```

See `examples/minimal.nv` for a runnable tour:

    noct run examples/minimal.nv

## Tests

    noct test

Seven suites cover parsing and round trips, invalid spellings, domain
ranges and ownership, ordering, `next_in_domain` overflow, the catalog, and
the barrel surface.

## Limitations

- The field is exactly four digits and only the `E` (error) prefix is
  modelled; warning codes such as `W0101` are not representable.
- `E4000` - `E9999` are reserved-but-unassigned and rejected rather than
  given a provisional domain.
- `compare` is total even for invalid codes (an unknown domain ranks after
  the four reserved ones), but the order is only meaningful for valid codes.
- The catalog is a hand-curated subset of real compiler diagnostics; it is
  not a registry and can lag the compiler.
- `next_in_domain` only advances; there is no `previous_in_domain`.
