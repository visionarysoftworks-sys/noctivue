# panic-hooks

Panic hooks as explicit, inspectable values: a labelled `HookChain` and a
stable message-formatting pipeline.

Priority: **P0 - Launch critical**. Domain: Core Types, Errors & Diagnostics.
Contract: [`docs/STDLIB_FOUNDATION.md`](../../../docs/STDLIB_FOUNDATION.md)
("Panic Hooks").

> **This is a value-level model, not runtime interception.** The language has
> no hook-installation primitive into the runtime, so nothing here changes how
> a real panic is reported. There is no global registry, no hidden mutable
> state, and no process-wide installation: every operation takes a chain and
> returns a fresh chain (or a scalar). See
> [`docs/LANGUAGE_DISCOVERED_LIMITATIONS.md`](../../../docs/LANGUAGE_DISCOVERED_LIMITATIONS.md).

## Modules

| Module | Responsibility |
| --- | --- |
| `hooks` | `Hook`, `HookChain`; `empty_chain`, `add`, `remove`, `hook_count`, `labels`, `is_installed`, `describe` |
| `format` | `format_message`, `panic_once` |
| `api` | Package metadata: `package_name`, `package_priority`, `capabilities`, `capability_count` |

`lib/main.nv` is the barrel and re-exports all three namespaces.

## Public API

- `Hook { id: Int, label: String }` - one hook.
- `HookChain { hooks: [Hook] }` - an ordered chain, first added first.
- `empty_chain() -> HookChain` - no hooks.
- `add(chain, label) -> Result<HookChain, String>` - append a hook with the
  next id. Rejects an empty label and a duplicate label.
- `remove(chain, id) -> Result<HookChain, String>` - drop the hook with that
  id; errors when absent. Ids are not renumbered.
- `hook_count(chain) -> Int` - number of hooks.
- `labels(chain) -> [String]` - labels in chain order.
- `is_installed(chain) -> Bool` - true when the chain is non-empty. It means
  "present in this chain value", never "installed in the runtime".
- `format_message(chain, message) -> Result<String, String>` - prefix the
  message with one stable tag per hook; rejects an empty message.
- `panic_once(chain, message) -> Result<String, String>` - format the
  message and document that a panic never returns. The result is **always
  `Err`**: `panic: <formatted> (panic does not return)`, or the
  empty-message error.
- `describe(chain) -> String` - deterministic one-line summary, e.g.
  `hook chain: 2 hooks [0:capture, 1:log]`.

## Ids

`add` assigns `id` = one more than the highest id currently in the chain
(0 for an empty chain); `remove` never renumbers. Because the chain is the
whole state, removing the highest hook frees its id for the next `add` -
there is no allocator remembering it. Duplicate labels are rejected, so a
label identifies a hook as long as no two hooks share it.

## Tags

Each hook contributes `[panic:<id>:<label>] ` (trailing space). Hooks apply
in chain order, so the first hook's tag is outermost (leftmost) and the last
is closest to the message:

    chain = [0:capture, 1:log]
    format_message(chain, "boom")
    => "[panic:0:capture] [panic:1:log] boom"

The tag depends only on the hook value - never on time, the environment, or
global state.

## Mapping the blueprint surface

The blueprint lists runtime-flavoured names; this value model maps them
honestly:

| Blueprint | Value-level model |
| --- | --- |
| `install(hook)` | `add(chain, label)` |
| `restore()` | `remove(chain, id)` |
| `hook_count` | `hook_count(chain)` |
| `panic_once(message)` | `panic_once(chain, message)` |
| `set_panic_message` | `format_message(chain, message)` |
| `panic_message` | the `Ok` text of `format_message` |
| `is_installed` | `is_installed(chain)` |

## Usage

```noctivue
import panic_hooks

fn main():
    let first = panic_hooks::add(panic_hooks::empty_chain(), "capture")
    match first:
        Ok(chain):
            match panic_hooks::format_message(chain, "boom"):
                Ok(text): println(text)
                Err(e): println("bad message: {e}")
        Err(e):
            println("bad hook: {e}")
```

See `examples/minimal.nv` for a runnable tour:

    noct run examples/minimal.nv

## Tests

    noct test

Four suites cover the chain value model (ids, validation, removal,
description), message formatting (tags, order, empty message), `panic_once`
(always an error, never a success), and the barrel surface.

## Limitations

- No runtime interception: this package cannot install a hook in the panic
  path, and does not pretend to.
- `panic_once` never returns `Ok`; it models the non-returning outcome as
  `Err` text.
- Labels are compared exactly (case- and whitespace-sensitive) and may
  contain any characters; the tag rendering does not escape them.
- List growth uses `list_append_builtin`, so like other stdlib packages that
  build lists, this package is interpreter/typecheck-only on native
  backends today.
