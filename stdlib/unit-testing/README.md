# unit-testing

Unit Testing - Help developers validate unit testing behavior through repeatable tests, actionable reports and CI-friendly output.

Priority: **P0 - Launch critical**. Domain: Testing, Quality & Verification.

Status: **0.0.1 scaffold**. This package declares its planned primitive surface
and is not yet implemented. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../docs/STDLIB_FOUNDATION.md).

## Planned primitives

- TestSuite
- test_case(name, body)
- run / run_filtered
- TestReport { passed, failed, skipped }
- assert helpers
- temporary_directory
- deterministic output

## Dependencies

Build after: assertions.

## Tests

    noct test
