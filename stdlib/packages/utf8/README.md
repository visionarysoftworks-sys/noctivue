# utf8

Strict UTF-8 validation, decoding, encoding, measuring and lossy repair for
Noctivue byte lists and strings. Every rule of UTF-8 is enforced: overlong
encodings, surrogate code points, values above `U+10FFFF`, bad continuation
bytes and truncated sequences are rejected with a structured error.

Priority: **P0 - Launch critical**. Domain: Text, Unicode & Internationalization.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## API

Import the barrel with `import utf8`, or a module directly (`error`, `scan`,
`validate`, `decode`, `encode`, `text`, `replace`).

### Error type

```nv
export struct Utf8Error:
    offset: Int
    reason: String
```

`offset` is the start of the invalid sequence, so `bytes[0..offset]` is always
valid UTF-8 (the `valid_up_to` invariant). `reason` names the rule that was
broken. `describe(e)` renders `invalid UTF-8 at byte 3: truncated sequence`.

### Validation and ASCII

| Function | Signature | Notes |
| --- | --- | --- |
| `validate` | `fn validate(bytes: [Int]) -> Result<(), Utf8Error>` | Full UTF-8 rules; every element must be `0..=255`. |
| `is_ascii` | `fn is_ascii(bytes: [Int]) -> Bool` | Every element in `0..=127`; an empty list is ASCII. |

### Decoding and encoding

| Function | Signature | Notes |
| --- | --- | --- |
| `decode` | `fn decode(bytes: [Int]) -> Result<[Int], Utf8Error>` | Code points in order; the first invalid sequence is the error. |
| `encode` | `fn encode(codepoints: [Int]) -> Result<[Int], String>` | Rejects negatives, surrogates and values above `U+10FFFF`. |

`encode` reports the index of the first invalid code point. A successful
`decode(encode(cps))` returns `cps` exactly.

### Strings

| Function | Signature | Notes |
| --- | --- | --- |
| `byte_length` | `fn byte_length(text: String) -> Int` | UTF-8 byte count (`text.length`). |
| `char_boundaries` | `fn char_boundaries(text: String) -> [Int]` | Byte offsets of every character boundary; starts at `0`, ends at `text.length`. |

Noctivue `String` values are UTF-8 and `s[i]` indexes characters, while
`String.length` counts bytes. `char_boundaries` bridges the two: `"aé"` gives
`[0, 1, 3]`, and `""` gives `[0]`.

### Lossy repair

`replace_invalid(bytes: [Int]) -> [Int]` replaces each **maximal ill-formed
subsequence** with one U+FFFD (`EF BF BD`), following the Unicode convention:

- a valid sequence is copied unchanged;
- a truncated sequence replaces its whole prefix with one U+FFFD;
- a bad continuation replaces the prefix up to the bad byte, so the bad byte is
  examined again on its own;
- an invalid lead byte (stray continuation, `0xC0`/`0xC1`, `0xF5..0xFF`, or a
  value outside `0..255`) is replaced by itself.

The result is always valid UTF-8.

## Example

```nv
import utf8

match utf8::decode([0x68, 0xC3, 0xA9]):
    Ok(codes): println("code points: {codes.length}")
    Err(e): println(utf8::describe(e))
```

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

## Tests

    noct test

Six suites cover the full validation matrix (overlong, surrogate, above-max,
truncation, bad continuation, byte range), decode/encode values and boundaries,
the round trip, string boundaries, and maximal-subpart replacement.

## Dependencies

None beyond the language core. List building uses the interpreter/typecheck
builtin `list_append_builtin` (the native backends do not implement it yet), so
this package is verified with `noct test` and `noct run`.
