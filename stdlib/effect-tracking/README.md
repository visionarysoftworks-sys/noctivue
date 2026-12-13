# effect-tracking

Effect Tracking - Declare and check effects (I/O, network, time, randomness) in function signatures.

Priority: **P1 - Launch differentiator**. Domain: The Noctivue Edge.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- Effect (io, network, time, random, process)
- EffectSet
- mark / has
- describe
- require(effect)
- merge / difference

## Dependencies

Build after: none beyond the language core.

## Tests

    noct test
