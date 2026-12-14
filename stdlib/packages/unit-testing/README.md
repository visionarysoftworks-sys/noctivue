# unit-testing

A tiny deterministic test harness for Noctivue packages: named cases,
duplicate-free suites, stable pass/fail/skip reports, and validated
scratch-directory names. The runtime's `noct test` runs files; this package
gives the tests inside a file structure and a report.

Priority: **P0 - Launch critical**. Domain: Testing, Quality & Verification.

Status: **implemented (0.0.1)**. Pure `.nv` with no dependencies beyond the
language core and this package's own modules. The contract is defined in
[`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md).

## Layout

- `lib/text.nv` - character-aware `char_count`, `text_contains`,
  `text_starts_with` (internal).
- `lib/case.nv` - `TestCase`, `test_case`, `skip`, `is_skipped`,
  `skip_problem`.
- `lib/suite.nv` - `TestSuite`, `empty_suite`, `add`, `contains_name`.
- `lib/report.nv` - `TestReport`, `run`, `run_suite`, `run_filtered`,
  `summarize`, `is_success`, `report_status`.
- `lib/temp.nv` - `temporary_directory`, `name_problem`.
- `lib/api.nv` - package name, priority, and the implemented capability
  list.
- `lib/main.nv` - barrel: re-exports every module.

## Public API

Import the barrel (`lib/main.nv`); every item is available flat, and the
module namespaces are re-exported too.

| Item | Signature | Notes |
| --- | --- | --- |
| `test_case` | `(String, Bool) -> Result<TestCase, String>` | rejects an empty name and the reserved skip marker |
| `skip` | `(String, String) -> TestCase` | a passing case named `[skip] <name>: <reason>` |
| `is_skipped` | `(TestCase) -> Bool` | true when the name carries the skip marker |
| `skip_problem` | `(String, String) -> Option<String>` | pure validation predicate for `skip` |
| `empty_suite` | `() -> TestSuite` | no cases |
| `add` | `(TestSuite, TestCase) -> Result<TestSuite, String>` | rejects a duplicate name; returns a fresh suite |
| `contains_name` | `(TestSuite, String) -> Bool` | duplicate check |
| `run` | `(TestSuite) -> TestReport` | contract name; **shadowed by the builtin `run`** - call `run_suite` |
| `run_suite` | `(TestSuite) -> TestReport` | callable form of `run` |
| `run_filtered` | `(TestSuite, String) -> TestReport` | keeps names containing the filter; `""` matches all |
| `summarize` | `(TestReport) -> String` | stable multi-line summary |
| `is_success` | `(TestReport) -> Bool` | true when nothing failed |
| `report_status` | `(TestReport) -> String` | `"PASS"` or `"FAIL"` |
| `temporary_directory` | `(String) -> Result<String, String>` | validated relative scratch path; **no IO** |
| `name_problem` | `(String) -> Option<String>` | pure validation predicate for the scratch name |

## Semantics

### Cases and skips

`TestCase` carries only a name and a pass/fail bit. There is no skip flag,
so `skip` returns a **passing** case whose name starts with the reserved
marker `"[skip] "` and carries the reason:

```
[skip] network fetch: offline machine
```

`test_case` rejects names that start with the marker, so `run` can classify
unambiguously: a marked case is counted as skipped, never as passed or
failed. `skip` requires a non-empty name and reason; `skip_problem` returns
the exact message instead of panicking.

### Suites

`add` compares the full stored name, rejects duplicates, and returns a fresh
suite - the input is never mutated. A skipped case and a regular case only
collide when their full names are identical.

### Reports

`run_suite`/`run_filtered` walk the suite in order and produce:

```noctivue
TestReport {
    passed: Int
    failed: Int
    skipped: Int
    failures: [String]
}
```

Failed names are appended to `failures` in suite order, so output is stable.
`summarize` renders a status line and one line per failure:

```
PASS: 2 passed, 0 failed, 1 skipped
FAIL: 1 passed, 2 failed, 0 skipped
  failed: beta
  failed: gamma
```

`is_success` only checks `failed == 0`; skips do not fail a run.

### Scratch directories

`temporary_directory` performs **no IO**. It validates a relative name and
returns `"noct-test-tmp/<name>"`; the caller creates the directory and
removes it afterwards. Rejected names include empty strings, absolute paths
(`/x`, `\x`, `C:\x`), empty segments (`a//b`, a trailing separator),
`.`/`..` segments, and `:`. Both `/` and `\` are treated as separators.

## Usage

```noctivue
import main

fn main():
    let made = main::test_case("adds numbers", true)
    match made:
        Ok(item):
            let built = main::add(main::empty_suite(), item)
            match built:
                Ok(value): println(main::summarize(main::run_suite(value)))
                Err(e): println("duplicate: {e}")
        Err(e): println("bad case: {e}")
```

See `examples/minimal.nv` for a runnable tour:

    noct run examples/minimal.nv

Output:

```
FAIL: 1 passed, 1 failed, 1 skipped
  failed: rejects duplicates
PASS: 1 passed, 0 failed, 0 skipped
scratch directory (caller creates/cleans): noct-test-tmp/demo
```

## Tests

    noct test

Eight suites cover the scaffold surface, case validation and skips, suite
appends and duplicates, run classification, filtering, report rendering,
temporary-directory validation, and the barrel.

## Limitations

- The toolchain has a built-in `run(component)` that shadows every user
  function named `run`, even when qualified. The contract-named `run` exists
  for surface completeness, but callers must use `run_suite`.
- `TestCase` has no skip flag, so skips are encoded in the name (documented
  above) rather than a separate field.
- Suites grow through `list_append_builtin`, which the interpreter and
  typechecker implement but native backends do not yet; native builds of this
  package are blocked by that backend gap.
- `temporary_directory` does not create or clean anything; lifetime is the
  caller's responsibility.
