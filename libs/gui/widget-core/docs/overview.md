# widget-core design notes

## Identity is a path, not a counter

`WidgetId` is a root-to-node path of child slots: `[]` is the root, `[0, 2]` is
the third child of the first child. Consequences:

- Deterministic: two independently built trees agree, so tests and snapshots
  need no allocator.
- Serializable: `id_key` renders `/0/2`, `parse_key` reads it back.
- Comparable: lexicographic order is pre-order tree order, which is exactly the
  order accessibility and focus traversal want.
- Bounded: depth is capped by `max_depth`, and segments are non-negative, so an
  adversarial id cannot cause unbounded traversal.

## Properties are an ordered, typed bag

A property is `(key, custom name, value)` where the value is one of `Text`,
`Flag`, `Number`, or `Identity`. `set_property` replaces in place, so the order
is stable and reproducible. `Custom` properties are keyed by their name.

The bag never inspects a renderer: it is data a renderer, a stylesheet engine, or
an accessibility tree can read.

## Flags prevent impossible states by construction

`WidgetFlags` is a plain struct with explicit transitions. Invalid operations
are errors, and disabling/hiding clears transient interaction state, so the
enumeration of reachable states stays small. `validate` cross-checks an arena for
states that were forced from outside.

## The arena is flat

`WidgetArena` stores `WidgetRecord`s in a list keyed by `WidgetId` path. There is
no recursive type and no pointer graph, so copying is cheap to reason about and
serialization is trivial. Traversal (`preorder`, `children`, `descendants`)
derives structure from paths and sorts deterministically.

## Semantic roles stay native-agnostic

`SemanticRole` names what a widget is to a user. The bridge to the native GUI
library's `AccessibilityRole` is intentionally not here; see the README
limitations.

## Language conventions this package obeys

These were learned from the compiler while building it:

- `Option<T>` / `Result<T, E>` use angle brackets, never square brackets.
- Unit enum variants are declared `Name()` but used **bare** (`Name`) in
  expressions and match patterns.
- Foreign enum variants cannot appear in match patterns; use an equality chain.
- A single-line match arm must be an expression: assignments need a block body.
- Struct literals cannot appear directly inside a call argument; bind first.
- Multi-line boolean expressions are not continued implicitly; use sequential
  assignments.
- String interpolation accepts a simple identifier or field access, not a call:
  bind the value first.
- Module access is `module::name`; a dot is field access.
