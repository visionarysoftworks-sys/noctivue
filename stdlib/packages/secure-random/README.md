# secure-random

Entropy sources and uniform draws with explicit, honest failure - no
ambient randomness and no security claims this runtime cannot back.

Priority: **P0 - Launch critical**. Domain: Security, Cryptography & Identity.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## Security status (read this first)

This toolchain exposes **no OS entropy builtin**. Randomness in Noctivue is
an explicitly seeded generator threaded by the caller (ADR-021), and
`secure-random` will not dress that up as secure:

- `system_source()` is **unavailable**: every draw returns
  `entropy unavailable: no OS entropy provider is exposed by this runtime`.
  It is never silently replaced by a pseudo-random stream.
- `test_source(seed)` is a deterministic 32-bit LCG for reproducible tests
  and examples. It is **not cryptographic**: never use it for keys,
  tokens, passwords, nonces or anything an attacker can observe.
- When the runtime gains a real OS entropy provider, `system_source` is the
  single place that changes; the `EntropySource` contract and all draws
  stay the same.

## Threat model

| Adversary | Covered? |
| --- | --- |
| Predicts output of the test source | **No** - by design; it is seedable and public |
| Observes timing / memory of `random_int` | Not claimed |
| Lacks OS entropy in this runtime | Handled explicitly: an error, not weak bytes |
| Needs unbiased integers in a range | Yes - rejection sampling removes modulo bias |

## Layout

| Module | Contents |
| --- | --- |
| `lib/source.nv` | `EntropySource`, `system_source`, `test_source`, `limited_source`, accessors, `describe_source` |
| `lib/draw.nv` | `fill`, `random_bytes`, bias-free `random_int`, `Entropy`, `IntDraw` |
| `lib/errors.nv` | request limit and error messages |
| `lib/api.nv` | package metadata and capability list |
| `lib/main.nv` | barrel (`export *`) |

## API

### Sources (`source.nv`)

- `EntropySource { kind, seed, cursor, remaining }` - a plain value; draws
  return the advanced source, so state is threaded, never global.
- `system_source() -> EntropySource` - the OS-backed source; unavailable in
  this runtime (documented above).
- `test_source(seed) -> EntropySource` - deterministic, non-cryptographic,
  unlimited. Same seed replays the same sequence; sequential seeds diverge
  immediately.
- `limited_source(seed, budget) -> EntropySource` - deterministic with a
  byte budget; a negative budget is clamped to `0`.
- `source_name(source) -> String` - `"system"` or `"deterministic"`.
- `is_system(source) -> Bool`.
- `remaining(source) -> Int` - bytes left, or `-1` for unlimited.
- `is_available(source) -> Bool` - false for the system source and for an
  exhausted budget.
- `describe_source(source) -> String` - `system (unavailable)`,
  `deterministic (unlimited)` or `deterministic (N bytes left)`.

### Draws (`draw.nv`)

- `fill(source, count) -> Result<Entropy, String>` - `count` bytes plus the
  advanced source. `Entropy { bytes: [Int], source: EntropySource }`.
- `random_bytes(count) -> Result<[Int], String>` - the contract shape over
  the system source; always an error here (unavailable for a valid count,
  invalid count otherwise).
- `random_int(source, minimum, maximum) -> Result<IntDraw, String>` -
  uniform in the inclusive range. `IntDraw { value, source }`.

### Errors (`errors.nv`)

- `max_request_bytes() -> Int` - one mebibyte (`1048576`).
- `error_unavailable()` - no OS entropy provider.
- `error_exhausted()` - request exceeds the source budget.
- `error_invalid_count(count)` - negative or above the limit.
- `error_invalid_range(minimum, maximum)` - inverted range or span above
  `2^32`.

## Bias-free integers by rejection

`random_int` draws a uniform 32-bit candidate `n` and accepts it only when
`n < limit`, where `limit = 2^32 - (2^32 % span)` is the largest multiple of
the span that fits in 32 bits. Every residue occurs exactly
`2^32 / span` times among accepted candidates, so `minimum + n % span` is
exactly uniform - no modulo bias. Rejected candidates are discarded and 4
more bytes are drawn; at most half of the candidates are rejected.

The span must be in `1..=2^32`. Bounds whose difference overflows `Int` are
outside the contract: the language does not guarantee wrapping arithmetic,
so the span check cannot detect every overflow.

## Example

    noct run examples/minimal.nv

```
system source: system (unavailable)
deterministic bytes: 22 147 56 96 6 114 30 223
roll 1..=6: 5
random_bytes: entropy unavailable: no OS entropy provider is exposed by this runtime
```

The byte values are the deterministic replay of `test_source(42)`; they are
stable by construction and asserted in the tests.

## Dependencies

None beyond the language core.

## Tests

From this directory:

    noct test

The suite covers source kinds and budgets, replayable determinism, byte
range, zero-length draws, invalid counts, explicit system unavailability,
budget exhaustion, and integer draws (replay, range, single-value range,
full 32-bit span, invalid ranges, exhaustion mid-rejection).
