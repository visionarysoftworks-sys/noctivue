# utf8

UTF-8 - Support utf-8 with Unicode-aware behavior, locale correctness and explicit handling of malformed or unsupported input.

Priority: **P0 - Launch critical**. Domain: Text, Unicode & Internationalization.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- validate(bytes) -> Result<(), Utf8Error>
- decode(bytes) -> Result<[Int] codepoints, Utf8Error>
- encode(codepoints) -> [Int]
- byte_length(text)
- char_boundaries(text)
- replace_invalid(bytes)
- is_ascii(bytes)

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
