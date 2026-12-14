# byte-order

Explicit endianness for binary codecs: read and write integers from byte
lists, swap bytes, and name the byte order you mean. Nothing here guesses an
order from the host except `native_endian()`, whose platform rule is
documented below.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## API

Import the barrel with `import byte_order` (or a module directly: `endian`,
`read`, `write`, `swap`).

### `endian`

| Function | Signature | Notes |
| --- | --- | --- |
| `Endian` | `enum Endian: Little() Big()` | Unit variants; use them bare (`Little`). |
| `endian_name` | `fn endian_name(value: Endian) -> String` | `"little"` / `"big"`. |
| `endian_from_name` | `fn endian_from_name(name: String) -> Result<Endian, String>` | Rejects anything else. |
| `native_endian` | `fn native_endian() -> Endian` | See the platform rule. |

**Platform rule.** Every target Noctivue currently supports (x86-64 and
AArch64 on Windows, Linux and macOS) is little-endian, so `native_endian()`
returns `Little`. The language cannot reinterpret an `Int` as bytes, so this
is a documented rule rather than a runtime probe; if a big-endian target is
ever supported, that function is the single place to change. Callers that
care already pass an explicit `Endian`.

### `read`

All readers take `(bytes: [Int], offset: Int, order: Endian)` and return
`Result<Int, String>`.

| Function | Width |
| --- | --- |
| `read_u16` | unsigned 16-bit |
| `read_u32` | unsigned 32-bit |
| `read_u64` | unsigned 64-bit (see the `Int` limit) |
| `read_i16` | signed 16-bit, two's complement |
| `read_i32` | signed 32-bit, two's complement |

Every byte must be in `0..=255`. Bounds errors name the byte offsets:

    read_u16: need 2 bytes at offset 1, buffer length 2
    read_u16: offset -1 is negative
    read_u32: byte at offset 2 is -1, expected 0..255

### `write`

| Function | Signature |
| --- | --- |
| `write_u16` | `fn write_u16(value: Int, order: Endian) -> Result<[Int], String>` |
| `write_u32` | `fn write_u32(value: Int, order: Endian) -> Result<[Int], String>` |
| `write_u64` | `fn write_u64(value: Int, order: Endian) -> Result<[Int], String>` |
| `write_i16` | `fn write_i16(value: Int, order: Endian) -> Result<[Int], String>` |
| `write_i32` | `fn write_i32(value: Int, order: Endian) -> Result<[Int], String>` |

Values outside the width are rejected, never truncated:
`write_u16(-1, Big)` is an error, `write_i32(2147483648, Big)` is an error.

### `swap`

| Function | Result range |
| --- | --- |
| `swap16(value: Int) -> Int` | `0..=65535` |
| `swap32(value: Int) -> Int` | `0..=4294967295` |
| `swap64(value: Int) -> Int` | signed 64-bit |

`swap16` / `swap32` reverse the low 16 / 32 bits of the two's complement
representation. `swap64` reverses all 64 bits and returns the signed value
with that bit pattern, so it is a total involution:
`swap64(swap64(x)) == x` for every `Int`.

## Representation limits

Noctivue `Int` is a **signed 64-bit** integer. `read_u64` / `write_u64`
therefore cover `0..=9223372036854775807`: the upper half of the unsigned
64-bit range has no `Int` representation. `read_u64` returns an error for it
(with the byte offset) instead of wrapping into a negative number, and
`write_u64` rejects negative input.

The language has no bitwise operators (`&`, `|`, `^`, `<<`, `>>`), so bytes are
extracted and combined with arithmetic: division and multiplication by 256,
`% 256`, and checked accumulation that fails before overflowing. See
`lib/swap.nv` for the floor-division trick that keeps negative values in their
two's complement form.

## Example

```nv
import byte_order

let record = [0xFE, 0xCA, 3, 0x02, 0x01]
match byte_order::read_u16(record, 0, byte_order::Little):
    Ok(magic): println("magic: {magic}")
    Err(e): println("bad record: {e}")
```

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

## Tests

    noct test

Six suites (`tests/*.nv`) cover endian names and the platform rule, reads,
writes, byte swapping, and round-trip properties for both byte orders:
`read(write(v, order), order) == v`, and reading the opposite order equals the
corresponding swap.

## Dependencies

None beyond the language core.
