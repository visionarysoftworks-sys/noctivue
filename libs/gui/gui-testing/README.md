# gui_testing

Headless test drivers and assertions for the Noctivue GUI feature libraries: a
deterministic clock, a widget/event harness, stable arena snapshots,
accessibility-tree assertions, adapter conformance hooks, and geometry checks.
It is deliberately **renderer-free**: no drawing, window handles, native
widgets, wall clock, or sleeps.

Version `0.0.1` is the first release and the public surface is pre-stability.

## Public surface

One `lib/main.nv` re-exports eight namespaces:

| Namespace | What it provides |
| --- | --- |
| `clock` | `FakeClock` and explicit time: `fake_clock`, `zero_clock`, `now`, `advance`, `try_advance`, `set_now`, `clock_describe` |
| `harness` | `Harness` (arena + events + clock + log) and drivers: `empty_harness`, `with_arena`, `with_clock`, `advance_clock`, `record_log`, `send_event`, `send_events`, `drain_events`, `log_entries`, `event_count`, `log_count`, `event_descriptions`, `attach_root`, `attach_child`, `set_widget_flags`, `set_widget_property` |
| `snapshot` | Stable arena summaries: `snapshot`, `snapshot_arena`, `snapshot_lines`, `widget_line`, `render_properties`, `render_property`, `render_property_value`, `plain_property_value` |
| `projection` | Arena to accessibility tree: `project_arena`, `accessible_role_name_of` |
| `expectations` | Non-panicking expectations returning `Result<String, String>`: `expect_widget`, `expect_property`, `expect_role`, `expect_event_count`, `expect_log_contains` |
| `a11y_assertions` | Tree assertions returning `Result<(), String>`: `assert_tree_valid`, `assert_node_count`, `assert_contains_role`, `assert_has_node`, `assert_role_at` |
| `conformance` | `AdapterProfile` and capability checks: `adapter_profile`, `empty_adapter_profile`, `full_adapter_profile`, `adapter_hooks`, `capability_supported`, `with_capability`, `conformance_check`, `conformance_ok`, `adapter_profile_describe` |
| `layout_assertions` | Viewport and geometry checks on `gui_layout_constraints`: `viewport`, `tight_limits`, `describe_rect`, `assert_rect_valid`, `assert_point_inside`, `assert_size_within` |

## Minimal example

```noctivue
import clock
import conformance
import harness
import snapshot
import gui_event_routing::event as event
import gui_widget_core::semantics as semantics
import gui_widget_core::state as state

fn expect_step(value: Result<harness::Harness, String>) -> harness::Harness:
    match value:
        Ok(next): next
        Err(message): panic("step: {message}")

fn main():
    var driver = harness::empty_harness()
    driver = expect_step(harness::attach_root(driver, semantics::Button, [], state::interactive_flags()))
    driver = harness::send_event(driver, event::pointer_pressed(4, 5, event::Primary))
    driver = harness::advance_clock(driver, 16)
    let elapsed = clock::now(driver.clock)
    let events = harness::event_count(driver)
    println("after {elapsed}ms and {events} events:")
    println(snapshot::snapshot(driver))
    let profile = conformance::empty_adapter_profile("headless")
    let gaps = conformance::conformance_check(profile, conformance::adapter_hooks())
    let gap_count = gaps.length
    println("missing adapter capabilities: {gap_count}")
```

`examples/minimal.nv` is a complete, compiling example covering the harness,
expectations, accessibility assertions, conformance, and layout checks:

    noct run examples/minimal.nv

## Tests

    noct test

Seven focused suites cover harness accumulation, clock advance rejection,
snapshot stability (including insertion-order independence and escaping),
expectation failure messages, accessibility-tree assertions, conformance gaps,
and layout geometry.

## Direct dependencies (0.0.1)

Registry packages, pinned exactly, all at tier `native`:
`gui_widget_core =0.0.2`, `gui_event_routing =0.0.1`,
`gui_accessibility_tree =0.0.2`, `gui_layout_constraints =0.0.1`.

The transitive closure (`gui_reactive_state`, `gui_theme_engine`) is locked by
`nestpkg.lock` but is not part of this package's public API.

## Ownership and error behavior

- Every value is immutable data. Driver functions take a `Harness` and return a
  new one; nothing is global or implicitly shared, and intermediate harnesses
  remain usable snapshots.
- Fallible operations return `Result<T, String>` with a specific message.
  `clock::try_advance` and `harness::advance_clock` reject negative durations;
  `clock::advance` is the panicking convenience for a programmer error.
- `expectations` never panics: every check returns `Result<String, String>`,
  where the error explains what was expected, what was found, and for a missing
  widget includes the full arena snapshot.
- `a11y_assertions` and `layout_assertions` return `Result<(), String>`; the
  unit value comes from a `unit_value` helper because `()` is a type but not an
  expression in Noctivue.
- Nothing reads the wall clock or waits: time moves only through `FakeClock`,
  so runs are reproducible.

## Harness model

`Harness { arena, events, clock, log }` keeps the four pieces of driver state
together:

- `events` holds the normalized events recorded since the last drain.
- `log` is append-only human history: arena edits, each recorded event, event
  rejections, clock changes, and drains. `drain_events` clears `events` but keeps
  the log.
- `send_event` validates the event first; an invalid hand-built event is
  rejected into the log instead of entering the recorded list.

## Limitations (0.0.1)

- Headless only: there is no renderer, native window, real input queue, or
  platform accessibility service. Adapters are simulated by declaring a
  `AdapterProfile`.
- `FakeClock` is whole milliseconds in an `Int`; clock addition is not
  overflow-checked (tests use small, human-scale durations).
- `projection::project_arena` needs a structurally valid arena. An invalid
  arena is an error with the structural reason, never a partial tree.
- `conformance_check` verifies declared capabilities, not a real adapter's
  behavior; a passing profile is a claim, not evidence.
- Snapshots are stable summaries for logs and golden tests, not a parser input.
- `snapshot` shares its name with the `gui_accessibility_tree::snapshot`
  module; a program importing both barrels should access the function through
  its module namespace (`snapshot::snapshot(...)`) and avoid unqualified use.
- The API is pre-stability: breaking changes are documented in the README
  rather than promised away.

## Compatibility notes for 0.0.1

- First release. `expect_property` compares the plain textual form (text
  unquoted); `snapshot::render_property_value` is the quoted display form.
