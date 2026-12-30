# math

The language's portable math foundation: integer helpers, constants,
descriptive statistics, and arithmetic-only trigonometry. Pure `.nv` with
no package dependencies and no builtins beyond ordinary `Int`/`Float`
arithmetic.

Status: runnable and migrating in small batches. `constants.nv` uses the
redesigned `derive` syntax and public-by-default visibility; the other modules
retain their legacy declarations and explicit `export` markers until their
migration batch. The flat modules are importable as `math::basic`,
`math::constants`, `math::statistics`, and `math::trigonometry`.

## Modules

| Module | File | Contents |
| --- | --- | --- |
| `math::basic` | `basic.nv` | `Int` range, gcd/lcm, primes, powers, factorials, sign/abs, list min/max |
| `math::constants` | `constants.nv` | Integer-width bounds and documented `Float` constants |
| `math::statistics` | `statistics.nv` | sum/min/max/mean/median/mode/variance/stddev over `[Int]` |
| `math::trigonometry` | `trigonometry.nv` | sin/cos/tan, sqrt, degree/radian conversion |

## API

### math::basic

| Item | Signature | Notes |
| --- | --- | --- |
| `int_max` / `int_min` | `() -> Int` | `2^63 - 1` / `-2^63` |
| `abs` | `(Int) -> Int` | exact result must be representable |
| `min_int` / `max_int` | `(Int, Int) -> Int` | scalar min/max |
| `min_of` / `max_of` | `([Int]) -> Option<Int>` | `None` on empty (absence, not an error) |
| `clamp_int` | `(Int, Int, Int) -> Int` | panics when `lo > hi` |
| `mul_checked` | `(Int, Int) -> Result<Int, String>` | overflow-checked product |
| `pow_int` | `(Int, Int) -> Int` | panics on negative exponent; unchecked result |
| `pow_int_checked` | `(Int, Int) -> Result<Int, String>` | `Err` on negative exponent or overflow |
| `gcd` / `lcm` | `(Int, Int) -> Int` | non-negative results; `gcd(0,0) == 0`, `lcm(_,0) == 0` |
| `is_even` / `is_odd` | `(Int) -> Bool` | negatives included |
| `abs_diff` | `(Int, Int) -> Int` | exact difference must be representable |
| `sign` | `(Int) -> Int` | `1`, `0`, or `-1` |
| `factorial` | `(Int) -> Int` | panics on negative input; unchecked result |
| `factorial_checked` | `(Int) -> Result<Int, String>` | `20!` fits, `21!` does not |
| `fibonacci` | `(Int) -> Int` | `fib(0)=0`, `fib(1)=1`; panics on negative input |
| `is_prime` | `(Int) -> Bool` | trial division; values below two are not prime |
| `next_prime` | `(Int) -> Int` | smallest prime `> n`; panics at the largest `Int` prime |

### math::constants

`int_bits`, `i8_min`/`i8_max`, `i16_min`/`i16_max`, `i32_min`/`i32_max`,
`u8_max`, `u16_max`, `u32_max` are `() -> Int`. `float_epsilon`,
`float_max`, `pi`, `tau`, `e_const` are `() -> Float`.

`Float` is 64-bit IEEE 754 and float literals are supported, so these are
real values. NaN and infinities are not exposed: there is no literal
spelling, and a computed NaN would silently falsify comparisons. The
signed `Int` range lives in `math::basic` next to the checked arithmetic.

### math::statistics

Every function returns `Result<Int, String>` and an **empty list is
always an explicit `Err`**, never a silent zero.

| Item | Signature | Semantics |
| --- | --- | --- |
| `sum` | `([Int]) -> Result<Int, String>` | exact sum |
| `min` / `max` | `([Int]) -> Result<Int, String>` | smallest/largest element |
| `mean` | `([Int]) -> Result<Int, String>` | truncates toward zero |
| `kth_smallest` | `([Int], Int) -> Int` | 0-based rank without sorting; panics out of range |
| `median` | `([Int]) -> Result<Int, String>` | middle, or truncated average of the two middles |
| `mode` | `([Int]) -> Result<Int, String>` | most frequent; ties go to the smallest value |
| `variance` | `([Int]) -> Result<Int, String>` | population variance, rounded down |
| `isqrt` | `(Int) -> Int` | floor square root; panics on negative |
| `stddev_of_variance` | `(Int) -> Int` | `isqrt` of a known variance |
| `stddev` | `([Int]) -> Result<Int, String>` | `isqrt(variance(xs))` |

The algorithms are O(n^2) and never grow or mutate the input list, so no
list-push builtin is needed. Arithmetic is ordinary `Int` arithmetic:
exact intermediates must stay representable, and overflow behavior is not
promised.

### math::trigonometry

| Item | Signature | Semantics |
| --- | --- | --- |
| `sin` / `cos` | `(Float) -> Float` | range reduction + 13-term Taylor; absolute error below `1e-12` on the reduced range |
| `tan` | `(Float) -> Result<Float, String>` | `Err` within `1e-12` of an odd multiple of `pi/2` |
| `sqrt` | `(Float) -> Result<Float, String>` | Newton after power-of-four normalization; `Err` on negative input |
| `degrees_to_radians` / `radians_to_degrees` | `(Float) -> Float` | angle conversion |
| `trig_pi` / `trig_tau` | `() -> Float` | self-contained mirrors of `math::constants` |
| `trig_reduce_angle`, `trig_sin_series`, `trig_cos_series` | helpers | exported because the linker drops unexported dependency items |

There are no `sin`/`cos`/`sqrt` builtins in the language; these are
honest arithmetic approximations with documented bounds, not hardware
math. Precision degrades for arguments whose magnitude is huge relative
to `2*pi` because range reduction uses `%`. Inverse trig (`asin`,
`acos`, `atan`), `exp`, and `log` are not provided.

## Tests

Tests live under `tests/` and import the modules by their stdlib path
(`import math::basic`). They are single-file programs:

```bash
noct run tests/basic_test.nv
noct run tests/constants_test.nv
noct run tests/statistics_test.nv
noct run tests/trigonometry_test.nv
```

Layout note: the flat modules are not a `nestpkg` package, so a relative
`import basic` from `tests/` cannot resolve. The `math::<module>` form
resolves against the toolchain's stdlib root, which is present in a source
checkout (or set explicitly with `NOCT_STDLIB`). Each test is otherwise
self-contained and exits 0 only when every assertion holds.

## Example

`examples/math_demo.nv`, run from this directory:

```bash
noct run examples/math_demo.nv
```

```text
gcd(54, 24) = 6
next_prime(100) = 101
2^62 = 4611686018427387904
2^63 refused: mul_checked: overflow
values = [4, 1, 4, 2, 9]
sum: 20
mean: 4
median: 4
mode: 4
variance: 7
stddev: 2
sum of []: error (statistics: sum of an empty list)
sin(pi/4) = 0.7071067811865475
cos(pi/4) = 0.7071067811865475
sqrt(2) = 1.414213562373095
```

## Limitations

- No arbitrary-precision arithmetic: unchecked helpers require exact
  results to fit in a signed 64-bit `Int`.
- Statistics is integer-only and lossy by documented rounding; it is not
  a floating-point statistics package.
- Trigonometry is approximate; see the bounds above. No inverse trig,
  exponential, or logarithm.
- Integers are 64-bit; `Float` constants do not include NaN/infinity.
