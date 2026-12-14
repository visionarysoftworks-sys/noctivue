# gui_notifications

Toast/notification queue model for the Noctivue GUI feature libraries:
severity levels, timeout policy, a bounded deduplicating queue with
deterministic eviction, accessible status announcements, theme token names,
stable descriptions, and toast-host placement metrics. It is deliberately
**renderer-free**: no drawing, window handles, timers, or native widgets live
here. A host decides when to call `tick` with a clock and an adapter decides
how to show or announce the result.

Version `0.0.1` is pre-stability. It is built against `gui_widget_core`
`0.0.2`, `gui_window_management` `0.0.1`, `gui_event_routing` `0.0.1`,
`gui_theme_engine` `0.0.1`, and `gui_accessibility_tree` `0.0.2`.

## Public surface

One `lib/main.nv` re-exports nine namespaces:

| Namespace | What it provides |
| --- | --- |
| `severity` | `Severity` (`Info`, `Success`, `Warning`, `Error`), `all_severities`, `severity_name`, `severity_label`, `severity_rank`, `severity_from_name`, `severity_at_least`, `severity_is_urgent` |
| `policy` | Timeout policy: `max_timeout_ms`, `is_sticky_timeout`, `default_timeout_ms`, `normalize_timeout_ms`, `timeout_label` |
| `notification` | `Notification` and `notification`, `validate_notification`, `is_sticky`, `has_actions`, `action_count`, `same_content`, `is_expired`, `remaining_ms`, `with_title`, `with_message`, `with_timeout`, `with_severity`, `with_actions`, `notification_equal` |
| `queue` | `NotificationQueue` and `empty_queue`, `count`, `capacity`, `is_empty`, `at_capacity`, `next_id`, `find`, `contains`, `clear`, `push`, `dismiss`, `tick`, `expired`, `visible`, `highest`, `with_capacity` |
| `announce` | Accessible status metadata: `Politeness`, `politeness_name`, `politeness_for`, `Announcement`, `announcement_metadata`, `announcement`, `queue_announcements`, `to_accessible_node` |
| `style` | Theme token names: `style_token`, `accent_token`, `surface_token`, `text_style_token`, `icon_token`, `style_tokens`, `resolve_style` |
| `describe` | Stable text for logs and tests: `describe`, `describe_notification` |
| `host` | Toast placement and stack metrics: `Placement`, `all_placements`, `placement_name`, `placement_from_name`, `placement_is_top`, `placement_alignment`, `ToastStack`, `toast_stack`, `stack_height`, `stack_extent`, `stack_offset_y` |
| `lifecycle` | `apply_event`: window close clears the queue; other events are no-ops |

`Notification` is plain data with seven fields: `id`, `severity`, `title`,
`message`, `timeout_ms`, `created_ms`, and `actions`. `NotificationQueue` is
`items`, `next_id`, and `max_visible`.

## Model

- **Severity order.** `Info` (0) < `Success` (1) < `Warning` (2) < `Error` (3).
  Warnings and errors are *urgent*: their announcements are assertive rather
  than polite.
- **Validation.** A notification title must be non-empty and its timeout
  non-negative. `0` is the documented **sticky** value: the item never expires
  on its own. Nothing is silently repaired.
- **Timeout policy.** Defaults are Info 5000 ms, Success 4000 ms, Warning
  8000 ms, and Error sticky. Positive requests are capped at 60000 ms by
  `normalize_timeout_ms`.
- **Queue invariants.** `push` validates the record, ignores a duplicate with
  the same title *and* message (the first entry wins and no id is consumed),
  assigns `next_id` (starting at 1), and never reuses an id. Ids advance even
  when the oldest entry is evicted.
- **Capacity.** When `items.length > max_visible`, the evicted entry is the
  lowest severity, then the oldest `created_ms`, then the smallest `id`. The
  policy is deterministic and independent of stored order. Stickiness only
  affects expiry; a sticky entry can still be evicted by capacity.
- **Expiry.** `tick(queue, now_ms)` removes every timed-out, non-sticky item.
  `expired` reports the same set in removal order (oldest `created_ms` first,
  then smallest id). A clock that reads before `created_ms` expires nothing.
- **Display order.** `visible` sorts by severity rank descending, then id
  ascending, so equal severities keep arrival order.
- **Announcements.** `announcement` is `"<Label>: <title>"`, or
  `"<Label>: <title>. <message>"` when a message exists. The message is
  verbatim. `to_accessible_node` projects it as a `RoleAlert` node with neutral
  default states.
- **Style tokens.** `notification.<severity>` is the base name; `.accent`,
  `.surface`, `.text`, and `.icon` suffix the parts of a toast.
  `resolve_style` looks the base token up in a theme `TokenSet`.

## Minimal example

```noctivue
import announce
import notification
import queue
import severity

fn toast(level: severity::Severity, title: String) -> notification::Notification:
    match notification::notification(0, level, title, "", 1000, 0, []):
        Ok(value): value
        Err(e): panic("expected notification: {e}")

main():
    match queue::empty_queue(2):
        Ok(blank):
            var q = blank
            match queue::push(q, toast(severity::Warning, "Low disk")):
                Ok(next):
                    q = next
                Err(e):
                    panic("expected push: {e}")
            for line in announce::queue_announcements(q):
                println(line)
        Err(e):
            panic("expected queue: {e}")
```

`examples/minimal.nv` is a complete, compiling example:

    noct run examples/minimal.nv

Expected output:

```text
notifications(3/3,next=4): #3 error "Build failed" "3 errors found" timeout=sticky created=200 actions=[]; #2 warning "Low disk" "90% used" timeout=8000ms created=100 actions=[]; #1 info "Saved" "Draft stored" timeout=5000ms created=0 actions=[]
after tick: 2 visible
announce: Error: Build failed. 3 errors found
announce: Warning: Low disk. 90% used
notifications(1/3,next=4): #3 error "Build failed" "3 errors found" timeout=sticky created=200 actions=[]
```

## Tests

The dependency closure is resolved from an isolated store so tests never touch
a developer cache:

```powershell
$env:NOCT_STORE="$env:TEMP\noct-store-notifications"
$env:NOCT_KEYS="$env:TEMP\noct-keys-notifications"
noct add gui_widget_core@=0.0.2 --index https://raw.githubusercontent.com/noctivue-language/registry/main
noct test
```

`nestpkg.lock` pins the exact registry versions and content hashes of the whole
closure. Eleven contract files cover severity order and round trips, timeout
policy, notification validation and expiry math, queue dedupe and eviction,
display ordering, sticky/timed expiry, dismissal errors, announcements and the
alert node, style tokens, descriptions, host metrics, and lifecycle handling.

## Direct dependencies

Registry packages, pinned exactly, tier native:

- `gui_widget_core =0.0.2` for `identity::WidgetId` in the accessible node.
- `gui_window_management =0.0.1` for `size::LogicalSize` in host metrics.
- `gui_event_routing =0.0.1` for `event::Event` in the lifecycle reaction.
- `gui_theme_engine =0.0.1` for `tokens::TokenSet` lookup in style resolution.
- `gui_accessibility_tree =0.0.2` for `node::AccessibleNode` and
  `role::RoleAlert`.

The native GUI library (`gui::widget`) is the SDK standard library, not a
package dependency, so it is not listed in `nestpkg.nvpm`.

## Limitations (0.0.1)

- No renderer, timer loop, or native toast window: `tick` takes the clock, and
  `host` is placement arithmetic only.
- No platform accessibility service. Announcements are metadata an adapter can
  consume; nothing is spoken or focused here.
- Action labels are carried but not routed: there is no activation event,
  keyboard shortcut, or callback model.
- Deduplication is exact title + message with first-wins semantics; there is no
  repeat counter or content refresh.
- No persistence or serialization; queues are in-memory values.
- Capacity eviction does not protect sticky items; only expiry respects them.
- The descriptions and snapshots are a stable human/diff format, not a parser
  input.

## Ownership and error behavior

- Every value is immutable data. Every operation returns a new value; nothing is
  global or implicitly shared.
- Fallible operations return `Result<T, String>` with a specific message:
  invalid notification fields, a non-positive queue capacity, and dismissing an
  unknown id are errors, never silent no-ops.
- A duplicate `push` and every `tick` are total and succeed.
- Ordering is deterministic: eviction and display order have explicit
  tie-breakers, and `expired` reports oldest first.
- `dismiss` removes every stored entry with the requested id; ids are unique
  after `push`, so this only matters for hand-built queues.
