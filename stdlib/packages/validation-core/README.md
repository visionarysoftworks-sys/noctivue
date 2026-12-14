# validation-core

Accumulating validation for Noctivue: collect every field error instead of
stopping at the first one.

A `Validation` is either clean or a non-empty ordered list of
`ValidationError { field, message }` values. Checks append to it, so a caller
sees all failures at once - useful for forms, configuration files and
diagnostics where one round trip should report everything.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Validation Core").

## Layout

| Module | Responsibility |
| --- | --- |
| `lib/error.nv` | `ValidationError`; `new_error`, `field_of`, `message_of`, `is_valid_error`, `validate_error`, `render_error` |
| `lib/validation.nv` | `Validation`; `valid`, `invalid`, `from_errors`, `add`, `and_then`, `merge_all`, `combine`, `error_count`, `has_error`, `fields`, `messages`, `summary`, `to_result`, `map_messages`, `is_valid`, `errors_of` |
| `lib/validator.nv` | concrete `Validator` for `String` fields: `validator`, `with_required`, `with_min_length`, `with_max_length`, `validate_text`, `field_name`, `add_error` |
| `lib/api.nv` | package metadata and the implemented capability list |
| `lib/main.nv` | barrel (`export *`) |

## API

### Errors (`error.nv`)

- `ValidationError { field: String, message: String }` - one field-scoped
  failure. The fields are public so the value crosses package boundaries.
- `new_error(field, message) -> Result<ValidationError, String>` - rejects an
  empty field or message. Whitespace is non-empty.
- `field_of(error) -> String`, `message_of(error) -> String`.
- `is_valid_error(error) -> Bool` - both parts non-empty.
- `validate_error(error) -> Result<ValidationError, String>` - re-checks a
  hand-built value and returns it on success.
- `render_error(error) -> String` - `field: message`.

### Validation (`validation.nv`)

- `Validation { errors: [ValidationError], is_valid: Bool }` - the invariant
  is `is_valid == (errors.length == 0)`; `is_valid(value)` enforces both parts,
  so an inconsistent hand-built value is never reported valid.
- `valid() -> Validation` - no errors.
- `invalid(field, message) -> Result<Validation, String>` - one checked error.
- `from_errors(list) -> Validation` - wraps an existing list; validity is
  `list.length == 0`.
- `add(first, second) -> Validation` - concatenate errors, `first` then
  `second`. `and_then` is the same operation named for sequencing.
- `merge_all(list) -> Validation` - combine every validation left to right;
  `combine` is the alias for the contract's `combine(validators)` shape.
- `error_count(value) -> Int`.
- `has_error(value, field) -> Bool`.
- `fields(value) -> [String]` - distinct field names in first-seen order.
- `messages(value) -> [String]` - every message in insertion order, including
  repeats for one field.
- `summary(value) -> String` - `valid`, or
  `N validation error(s): field: message; field: message`.
- `to_result(value, success) -> Result<String, String>` - `Ok(success)` when
  clean, otherwise `Err(summary)` so no message is lost.
- `map_messages(value, f) -> Validation` - transform messages, keeping fields
  and order.
- `is_valid(value) -> Bool`, `errors_of(value) -> [ValidationError]`.

### Validator (`validator.nv`)

`Validator<T>` cannot be generic in this toolchain, so this is the concrete
`Validator` for `String`: the field name plus length rules, no captured
closure.

- `Validator { field, required, min_length, max_length }` - `-1` means
  "no bound".
- `validator(field) -> Result<Validator, String>` - no rules; rejects an empty
  field.
- `with_required(validator) -> Validator`.
- `with_min_length(validator, n) -> Result<Validator, String>` - rejects a
  negative minimum.
- `with_max_length(validator, n) -> Result<Validator, String>` - rejects a
  negative maximum or one below the configured minimum.
- `validate_text(validator, value) -> Validation` - runs every rule and
  accumulates all failures.
- `field_name(validator) -> String`.

## Example

```nv
import validation
import validator

fn main():
    let name = validation::invalid("name", "must not be empty")
    let age = validation::invalid("age", "must be positive")
    ...
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Its output:

```text
errors: 2
field: name
field: age
summary: 2 validation error(s): name: must not be empty; age: must be positive
to_result: 2 validation error(s): name: must not be empty; age: must be positive
clean: saved
validator: 2 validation error(s): email: is required; email: must be at least 5 characters
```

## Semantics

- Errors accumulate. `add`, `merge_all` and `validate_text` never discard an
  earlier failure.
- Order is insertion order. `fields` is the one exception: it is first-seen
  order with duplicates removed; `messages` keeps every entry.
- A validation is valid exactly when it has no errors. The `is_valid` flag is
  derived, not authoritative.
- Empty field names and messages are rejected at construction, so every error
  produced by `invalid` is renderable.
- Everything is pure value data: no I/O, no globals, no hidden state.

## Tests

    noct test

The suite covers error construction/re-validation, accumulation and ordering,
first-seen field de-duplication, summary and `Result` conversion, inconsistent
hand-built values, the barrel, and every `Validator` rule including
accumulation of two failures for one field.

## Limitations

- `Validator<T>` is not generic: this toolchain does not reliably monomorphise
  generic functions, so `validator.nv` is the concrete `String` validator.
- List growth uses `list_append_builtin`, which is available to the
  interpreter and type checker but not implemented in native backends in this
  checkout; `fields`, `messages`, `add`, `merge_all` and `map_messages` are
  therefore runtime-dependent in the same way as `stdlib/collections`.
- There is no `const`; fixed values are total functions such as
  `max_value()` in other packages and the capability list in `api.nv`.
