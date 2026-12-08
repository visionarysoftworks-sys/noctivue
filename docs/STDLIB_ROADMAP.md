# Standard Library Completion Roadmap

**Status:** Capability assessment after M6 (2026-12-05). This is a
prioritization map, not a claim that the listed packages are complete or
portable across every backend.

## What “full” should mean

Noctivue should aim for the reliability, clear contracts, portability,
documentation, and measured performance of mature libraries such as Rust's
standard library, Go's `std`, Python's batteries, Swift Foundation, Java's
standard APIs, and focused leaders such as Serde and OpenTelemetry. Those
projects are comparison points for behavior and quality, not promises of API
compatibility or proof that Noctivue is already “best.”

For each public API, completion means: documented semantics and failure modes;
boundary and platform tests; interpreter/VM/native parity where the feature is
advertised on those backends; explicit target/capability rejection otherwise;
and benchmarks for performance-sensitive operations. “Runs in the
interpreter” alone is not cross-platform or release-backend support.

## Current ceilings and opportunities

The pure-language surface can grow immediately using current functions,
structs, enums, `Option`/`Result`, loops, ranges, and existing string/list
operations. It still has important constraints: generic functions and
general-purpose `Map`/`Set` values are absent; general list growth is not a
uniform cross-backend primitive; and some host-I/O builtins are interpreter-
or VM-only. UI modules describe data but have no pixel renderer. See
`stdlib/SPEC.md`, `BACKEND_STRATEGY.md`, `RUNTIME.md`, and `UI_SPEC.md` for
the detailed contracts. `stdlib/SPEC.md` is explicitly an M3 snapshot and
contains stale “reserved”/“not implemented” statements for later modules;
for present status, use the actual source tree, module status headers, and
the later-phase amendments rather than treating those old statements as a
current inventory.

| Library family (all current `stdlib/` families) | Mature reference points | What can be made substantially stronger now | Ceiling or prerequisite for a full, cross-platform library |
|---|---|---|---|
| `core` | Rust `core`, Go built-ins, Swift standard protocols | Complete and test the scalar conversions, comparisons, logic, and documented prelude surface; keep the API small and consistent. | `core/types` and `core/prelude` depend on language alias/import semantics; avoid exposing functions that backends do not support. |
| `option`, `result` | Rust `Option`/`Result`, Swift `Optional`/`Result` | Fill the monomorphic helper set, propagation examples, and consistent `None`/`Err` behavior. | Generic helper functions and trait-based error composition await language support; ensure backend parity for aggregate returns and `?`. |
| `error` | Rust `thiserror`/`anyhow`, Swift `Error` | Make `error/types` useful with clear constructors, messages, and conversion helpers. | Trait dispatch and the `traits`, `macros`, and `ffi` helper modules are reserved; do not imply they are implemented. |
| `collections` | Rust collections, Swift Collections, Kotlin collections | Improve `array`, `vector`, `list`, and `iterator` algorithms for the existing fixed-list/type-specific model; document complexity and empty-input behavior. | `Map`/`Set` values and generally usable growth are prerequisites for full maps, sets, queues, stacks, and idiomatic generic collections. |
| `strings` | Rust `String`/`str`, ICU, Unicode segmentation libraries | Audit and complete builder/push/pop/format behavior, FFI conversions, and non-ASCII tests across advertised backends. | Unicode grapheme/normalization APIs need appropriate primitives and an explicit Unicode data/version policy; byte or scalar indexing is not grapheme support. |
| `math` | Rust `f64`/libm, Python `math`/`statistics`, Java `Math` | Strengthen integer arithmetic, constants, overflow/precondition documentation, and tested basic float operations already supported. | High-quality trigonometry/statistics need a complete floating-point primitive set or a vetted libm boundary, numerical accuracy tests, and stable NaN/infinity/domain semantics. |
| `numbers` | Rust `num`/`rand`, Python `decimal`/`random` | Improve the explicit-seed deterministic RNG wrapper and fixed-width integer/float conveniences already in the language. | The checked-in `numbers/` implementation is currently `random.nv`; decimal arithmetic, distributions, and secure entropy are separate runtime/algorithm work. The current RNG is not cryptographic. |
| `time` | Rust `time`/Chrono, Java Time | Complete duration arithmetic and monotonic elapsed-time helpers with precise units and overflow behavior. | Wall-clock/calendar/timezone APIs need OS clock integration, a timezone database/version policy, and portable tests; monotonic `Instant` is not a date/time API. |
| `encoding` (currently JSON) | Serde, simd-json, Jackson | Improve validation, diagnostics, streaming/writer behavior, and struct round-trips for the supported JSON model. | General JSON objects/collections, enum derives, streaming scale, and backend parity depend on map representation, serializer support, and runtime/backend work. |
| `env` | Rust `std::env`/`config`, Go `os`, Python `os`/dotenv tooling | Harden env/config/dotenv precedence, diagnostics, and redaction rules. | `env/args` is reserved until argument ownership is specified; never log secret values by default. |
| `fs` | Rust `std::fs`, Go `io/fs`, Python `pathlib` | Improve path normalization, file/directory error contracts, deterministic listings, and cross-platform tests for current operations. | File watching is currently a limited polling-style surface; permissions and richer async/streaming APIs need explicit platform semantics and backend parity. |
| `io` | Rust `std::io`, Go `io`, Java streams | Strengthen current stdout and data-buffer contracts and test encoding/error behavior. | Stdin/stderr and general reader/writer streaming are not all implemented; require a consistent error, buffering, and host-I/O model across backends. |
| `net` (currently HTTP modules) | Go `net/http`, Rust `reqwest`/`hyper` | Improve request/response semantics, limits, timeout behavior, and integration tests around the existing HTTP surface. | The checked-in network surface is HTTP-focused; raw sockets, TLS/certificate policy, HTTP/2/3, and portable nonblocking I/O require runtime/backend work. |
| `db` | SQLite/rusqlite, Rust SQLx, JDBC | Deepen SQLite correctness, transactions, error mapping, and pool lifecycle within the current implementation. | Current pool is deliberately single-slot and database support is SQLite-focused; async multiplexing and other engines need runtime and driver work. |
| `concurrency` | Go channels, Tokio, Java concurrency | Improve the shipped structured `task`/`await`/`sleep` contract and cancellation documentation/tests. | Atomic/channel/mutex/sync modules and the ADR-024 readiness/executor wave are not shipped; VM/native support must not be implied. |
| `process` | Rust `std::process`, Go `os/exec`, Python `subprocess` | Improve command execution, exit-status, and environment behavior already present, with safe argument-vector APIs and tests. | `env/args`, signal handling, and explicit process termination need finalized ownership and platform semantics; platform-specific quoting must not be guessed. |
| `log` | Rust `tracing`/`log`, Go `slog`, Python `logging` | Keep the facade small; improve levels, filtering, structured fields, and deterministic sinks. | Structured/async sinks, redaction, and backend parity need explicit runtime contracts; a logging facade alone is not observability. |
| `observability` | OpenTelemetry, Rust `tracing`, Go metrics/tracing | Improve correlation, in-process metrics, span lifecycle, and exportable structured data. | Production exporters, propagation standards, sampling, and low-overhead native/VM behavior need integrations and performance evidence. |
| `resilience` | resilience4j, Polly, Tower middleware | Strengthen retry/backoff limits, circuit-breaker transitions, and graceful shutdown composition with HTTP/database calls. | Timer scheduling and cancellation are limited by the shipped executor; retries need idempotency guidance and must not hide unbounded work. |
| `testing` | Rust `test`/proptest, Go `testing`, Python pytest | Improve assertions, deterministic fixtures, and the existing CLI test experience. | `testing/test`, property testing, and mocking are reserved; property generation needs an RNG contract and harness integration, not just helper functions. |
| `gui` | Flutter, SwiftUI, Qt | Continue platform-neutral geometry, events, widgets, layouts, themes, and state-model design. | No current module opens a window, handles a real event loop, or renders pixels. Actual development-mode windows/browser rendering and release packaging are UI-M2 renderer/runtime deliverables, not M7. |

## In-tree libraries outside `stdlib/`

These are real first-party libraries/examples and should be developed alongside
the standard library, but they are not currently in the SDK stdlib catalog:

| Package | Reference points | Current contribution and next quality bar |
|---|---|---|
| `libs/semver` | Rust `semver`, npm `semver` | A reusable version/requirement parser; harden against the complete SemVer grammar, malformed-input diagnostics, and differential fixtures before relying on it for ecosystem-wide package resolution. |
| `libs/terminal` | Ratatui, Indicatif, rich/Colorama | Style, table, spinner, and progress helpers; test TTY detection, color capability, Unicode display width, non-TTY output, and accessibility. It is not a terminal UI framework yet. |
| `libs/ui` | Flutter, SwiftUI, React (model comparisons only) | Immutable widget/state model and diff prototype; UI-M2 still needs event-loop and native/browser renderers, visible pixels, hot development launch, and per-target release packaging. |

## Practical build order

1. **Finish source-level foundations:** core/error/Option/Result, fixed-list
   collections, strings, basic math, deterministic numbers, and duration APIs.
   Record generic/map/growth/Unicode/numeric boundaries instead of faking
   them.
2. **Make host APIs honest and portable:** JSON, env, filesystem, I/O, HTTP,
   SQLite, process, concurrency, logging, observability, and resilience.
   For each builtin, state which of interpreter, VM, Cranelift, and LLVM
   implement it and test each advertised target.
3. **Invest in data and platform gaps:** maps/sets, list/string builders,
   timezone data, networking/TLS, concurrency primitives, and testing
   harnesses each need a scoped language/runtime design and acceptance tests.
4. **Treat rendering as UI-M2:** `gui/` values are not a renderer. Window,
   browser, and release-package work needs separate target-specific
   end-to-end gates.
5. **Use M7 for package reach, not as a substitute for stdlib quality:** M7
   connects external libraries through declared tiers; it does not make
   missing native collection, Unicode, clock, networking, or GUI primitives
   disappear.

The full inventory and current file-level status remain in `stdlib/`,
`stdlib/SPEC.md`, `stdlib/dev.md`, and `IMPLEMENTATION_PLAN.md`.
