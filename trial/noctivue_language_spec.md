# Noctivue Language Design Specification

Status: **design proposal, not approved or compiler-valid**. This document
collects a coherent direction for review. It does not authorize implementation,
extension changes, website rewrites, or `.nv` source migration.

The user has selected an independent Noctivue identity rather than a Rust-like
surface, wants colons in place of assignment-style equals signs, and wants to
preserve the minimal / compact / expanded density ladder. The high-level
directions in §2 were selected in review on 2026-12-29. The remaining work is
to formalize the complete grammar and test it against the review corpus; no
major user-facing design choice is left unasked.

## 1. Design goals

1. Make Noctivue recognizable through a small number of consistent visual
   choices, not a large vocabulary of novelty words.
2. Make declarations, data, effects, and decisions apparent from their shape
   and line-leading labels.
3. Use colons for declaration bodies, typed fields/parameters, local value
   introduction, mutation, and route results. Keep `==` for equality; remove
   lone `=` as a binding or assignment operator.
4. Preserve three density levels. They are alternate renderings of the same
   construct and must have the same meaning and AST.
5. Keep ordinary code predictable: routes are finite decisions, pipelines are
   call sugar, and neither introduces hidden search, concurrency, or error
   handling.
6. Make the compiler, formatter, diagnostics, editor, and reference docs agree
   before migrating production `.nv` files.

Non-goals for this proposal:

- Making the core language a UI-only language.
- Making route rows a general logic-programming engine.
- Requiring every computation to be written as a pipeline.
- Adding new runtime behavior merely to make surface syntax look different.
- Claiming any proposed word is globally unique to Noctivue.

## 2. Status and design boundaries

### Firm constraints

- The language is being redesigned broadly; the LanePulse file is a stress
  example, not a specification.
- Assignment-style `=` is unwanted; equality remains `==`.
- Minimal, compact, and expanded code remain first-class density choices.
- Design and specification happen before implementation in a separate chat.

### User-selected directions

- Declarations use `archetype`/`state` for product/closed-sum data and
  `derive`/`shift` for pure/effect-capable functions. Keep `->` for result
  types; initially there are only these two effect categories.
- Bindings are colon-led: `let count: Int <- 0` is typed, `let count: value`
  is inferred, and updates use `name: value`. Remove lone `=` and compound
  assignments; use `<-` for typed initializers and parameter defaults.
- Use finite, ordered, first-match `route` instead of `match`. Routes produce
  values (including `Unit`) and are exhaustive by proof or final `otherwise`.
- Use `var` for reassignable locals; field mutation follows ownership rules.
- Use `contract`/`extend` instead of `trait`/`impl`. Contracts initially hold
  signatures only; allow at most one implementation per type/contract pair.
  Initial dispatch is static only, with no associated types, specialization, or
  dynamic dispatch.
- Use square brackets for generics, inline bounds (`T: Contract`), and
  `alias Name: Target`. Construct values with named calls and qualify all
  variants by their owning type.
- Keep `Option`/`Result`, `?`, and lazy `??`; unrelated errors require explicit
  conversion.
- Keep `import`, use `::` for modules and `.` for fields/members. Top-level
  declarations are public to all importers by default; `private` hides an
  implementation detail. Remove per-declaration `export`.
- Pipelines are left-associative call sugar with first-argument insertion and
  the lowest binary precedence.
- Closures use `\x => ...`, `\(x, y) => ...`, and `() => ...`; captures are
  explicit with `\[captures](parameters) => body`.
- Owned non-Copy values move by default; scalar or `Copy` values copy. Borrows
  use `&T`/`&mut T` with inferred lifetimes and multiple-shared-or-one-mutable
  aliasing rules.
- Use `async`/`await` and explicit `task_group:` scopes. A group body returns
  `Unit`; the first child error cancels siblings, cleanup finishes, then the
  error propagates. Cancellation is a separate control outcome, not a
  `Result` error. Leaving scope cancels unfinished children.
- Keep `const`, restrict mutable `static` access to `unsafe`, and keep `defer`
  for scope exits. Deferred cleanup is synchronous and cannot use `await` or
  `?`; a second panic during unwinding aborts.
- The UI package provides typed, hygienic declarative `model`/`pulse`/
  `surface`/`bind` expansions, not core keywords or general-purpose macros.
  Event handlers serialize writes as one transaction before dependent pulses
  recompute; a failed handler rolls back all of its writes.
- `ffi` alone marks foreign declarations as C ABI; foreign calls and raw
  pointers require `unsafe`. Safe wrappers define borrow/ownership transfer;
  library selection is build/package configuration.
- Mark C-compatible product layout with a `layout: C` directive at the start
  of the `archetype` body.
- Preserve minimal/compact/expanded density, indentation and equivalent brace
  blocks, and allow semicolons only in explicit brace blocks.
- Migrate `.nv` files with a converter after the core, tools, extension, and
  docs are ready; then remove the old grammar without a legacy parser mode.

### Proposals in this document

- `archetype`, `state`, `derive`, `shift`, `route`, `contract`, and `extend`
  form the selected core vocabulary direction.
- The core keeps a compact set of familiar control and systems concepts where
  familiarity helps more than renaming does.
- Core data-flow and control syntax is independent of UI framework syntax.

### Review and approval gate

- The grammar and selected semantic edges are written in §10.
- `trial/noctivue_language_example_corpus.md` exercises representative valid
  and invalid designs; all examples remain conceptual until implementation.
- `trial/noctivue_language_converter_coverage.md` records the committed
  `.nv` inventory and the evidence the future converter must report.
- Before approval, audit proposed keywords against current identifiers and
  packages, check every corpus example against §10, and resolve any
  contradictions.

Nothing in the proposal should be treated as accepted merely because it is
used consistently below.

## 3. Proposed visual grammar

The central visual pattern is **role word, named subject, colon, content**:

```nv
archetype Point:
    x: Int
    y: Int

derive manhattan(p: Point) -> Int:
    abs(p.x) + abs(p.y)

shift load_point(path: String) -> Result[Point, ReadError]:
    ...

route phase:
    SyncPhase.Idle: "idle"
    SyncPhase.Draining(total: n): "sending {n}"
    otherwise: "done"
```

The examples are illustrative. `Result[...]` and remaining punctuation still
need a complete EBNF, but the vocabulary and high-level semantics reflect the
user-selected direction.

### 3.1 Data declarations

Use `archetype` for product data and `state` for closed sum data:

```nv
archetype Point:
    x: Int
    y: Int

state Zone:
    Origin
    East(distance: Int)
    West(distance: Int)
```

`archetype` declares one value with named fields. `state` declares a closed set
of tagged alternatives, optionally carrying named fields. Here `state` means a
sum type; mutable/reactive UI state belongs to the separate `model` DSL.
Constructors name their fields and state variants stay qualified:

```nv
let point: Point(x: 3, y: 4)
let zone: Zone.East(distance: 3)
```

- Field declaration order defines layout unless an explicit representation
  form says otherwise; define the C-compatible representation form before
  implementation.
- Choice alternatives are closed and exhaustively checkable.
- A variant is written with its owning state type (`Zone.East(...)`), avoiding
  context-dependent constructor resolution.
- Avoid capitalization-based declaration inference; the declaration keyword
  says what is being declared.

### 3.2 Computations and effects

Use `derive` for a pure computation and `shift` for an effect-capable
computation:

```nv
derive area(width: Int, height: Int) -> Int:
    width * height

shift read_count(path: String) -> Result[Int, ReadError]:
    ...
```

Proposed semantic contract:

- `derive` cannot perform externally observable I/O, mutate shared state, or
  call a `shift` function. It may use local temporaries; those do not make the
  result effectful.
- `shift` may perform effects and may call either kind of function.
- The compiler checks these restrictions; they are not merely naming
  conventions.
- Effects are sequential unless explicitly expressed by a separate concurrency
  construct. A pipeline does not make work concurrent.
- A function's final expression is its value. `return` remains available for
  early exits.

The selected initial model is the coarse pure/effectful distinction, without
effect annotations or capabilities. Revisit a richer model only if library or
runtime requirements demonstrate a concrete need.

### 3.3 Routes and decisions

Use `route` as a finite, ordered, value-producing decision, replacing `match`:

```nv
derive classify(n: Int) -> String:
    route n:
        0: "zero"
        value if value > 0: "positive"
        otherwise: "negative"
```

Selected direction and proposed rules:

- Rows are tested from top to bottom; the first match wins.
- A row is `pattern [if pure_guard]: result`.
- A `route` must cover every possible value, either by a compiler-proven
  exhaustive set or a final `otherwise` row.
- Guarded rows do not by themselves prove exhaustiveness.
- The compiler diagnoses unreachable rows when it can prove them unreachable.
- A row may contain a block when it needs multiple steps; every value-producing
  block must yield a value of a compatible type.
- Routes always produce a value; use `Unit` when a branch performs actions.
- Guards are pure. Effects belong in the selected result/body, not in the
  process of deciding which row matches.
- `route` has no backtracking, relational search, or implicit retry behavior.

There is no separate statement-only form. A branch that performs actions
returns `Unit`.

### 3.4 Pipelines

Retain `|>` as optional, left-associative call sugar:

```nv
value |> normalize |> save(path: target)
```

Its exact desugaring is:

```nv
save(normalize(value), path: target)
```

For `value |> f(extra)`, insert `value` as the first positional argument:
`f(value, extra)`. It does not reorder named arguments, unwrap `Option` or
`Result`, catch errors, spawn work, or change evaluation order. A pipeline is
useful for a visible sequence of transformations; ordinary calls remain the
default for short computations.

The pipeline has the lowest binary precedence, is left-associative, and takes
an expression on the left and a callable name or call on the right:
`a + b |> f` means `f(a + b)`, and `value |> f(extra)` means
`f(value, extra)`. Parentheses are always available. The formatter adds them
only where needed to preserve the parsed tree.

### 3.5 Bindings and mutation

The selected inferred and typed forms use a colon, with `<-` separating an
explicit type from its initializer:

```nv
let name: "Ada"
let age: Int <- 36
var count: 0
count: count + 1
```

`let` introduces an immutable binding; `var` introduces a reassignable binding.
An update uses the same colon separator. A field or index may be the update
target only when the value is mutable under the chosen ownership rules:

```nv
console.filter_level: level
```

The colon is unambiguous by position: after an untyped `let`/`var` it
introduces the initializer; in a typed binding it introduces the type and
`<-` begins the initializer; at the start of a type field or function
parameter it introduces the type; in a route row it separates the result.
`<-` separates a typed local or top-level initializer and a parameter default.

Remove compound assignment operators such as `+=`; use the single colon update
form for every mutation.

### 3.6 Conditions and loops

Keep familiar control words where their behavior is already clear:

```nv
if count > 0:
    ...
else:
    ...

for item in items:
    ...

while running:
    ...

loop:
    ...
```

Proposed rules:

- Conditions are `Bool`; there is no truthiness.
- `if` is an expression when it has complete value-producing branches;
  otherwise its result is `Unit`. The type checker enforces branch agreement.
- `for` iterates values from an iterable protocol; range semantics are explicit
  about exclusive and inclusive ends.
- `while`, `loop`, `break`, and `continue` retain conventional structured
  control-flow meaning.
- `return` exits the current function, not a route or enclosing caller.

Allow compact single-expression bodies and expanded indented bodies.
Semicolon-packed multi-statement lines should not be the recommended compact
style.

### 3.7 Errors and optional values

Keep `Option[T]` for absence and `Result[T, E]` for recoverable failure.
`route` handles either explicitly; `?` propagates:

```nv
shift load(path: String) -> Result[Record, ReadError]:
    let bytes: read(path)?
    parse(bytes)?
```

Handle results with qualified alternatives:

```nv
route read(path):
    Result.Ok(value: bytes): parse(bytes)
    Result.Err(error: error): recover(error)
```

Proposed rules:

- `?` on `Result[T, E]` yields `T`; on `Result.Err(error: E)`, it returns that error
  from the enclosing function.
- `?` on `Option[T]` yields `T`; on `Option.None`, it returns `Option.None`.
- The enclosing function must return a compatible `Result` or `Option`;
  implicit conversion between unrelated error types is not allowed.
- Use `route` to handle, transform, or recover from a particular error.
- Keep `??` as the concise `Option` fallback; it does not handle `Result`.
- There is no implicit exception handling or hidden retry.

Built-in variants have named payloads: `Option.Some(value: item)`,
`Result.Ok(value: item)`, and `Result.Err(error: cause)`; `Option.None` has no
payload. Use explicit, type-qualified variants and label payload fields in
constructors and route patterns.
Unrelated error types require explicit conversion, typically by routing the
error and constructing the caller's error type. Do not introduce a second
implicit sequencing/“then” operator alongside `?`.

### 3.8 Modules, visibility, and packages

Keep explicit imports, but remove repetitive per-declaration `export`:

```nv
import geometry
import date as dates

geometry::area(3, 4)

private derive normalize_internal(value: Int) -> Int:
    ...

archetype Point:
    ...
```

Proposed rules:

- A source file is a module; package manifests remain separate from source
  grammar.
- Imports appear before declarations.
- Top-level declarations are available to all modules that can import the
  package, without an `export` marker.
- A `private` declaration is visible only within its defining module.
- `private` applies to module-level declarations; local bindings already have
  lexical scope and do not use it.
- Use `::` for module qualification and `.` for fields and members.

Do not add `export`, `pub`, or parallel import aliases such as `use`.

### 3.9 Generics, contracts, and methods

Use square brackets for generic parameters and type applications:

```nv
derive identity[T](value: T) -> T:
    value
```

Use `contract` for a behavioral interface and `extend` for its implementation:

```nv
contract Show:
    show(self: &Self) -> String

extend Point with Show:
    show(self: &Point) -> String:
        ...
```

- Put generic bounds on the parameter (`derive show[T: Show](...)`); do not
  use a separate `where` clause.
- Declare aliases with `alias UserId: Int`.
- The initial contract system has no associated types, dynamic dispatch, or
  specialization; generic bounds use static dispatch.
- Method lookup must be deterministic; ambiguity should be a compile-time
  error, not dependent on import order.
- At most one `extend` exists for a given type/contract pair; overlapping
  implementations are rejected.
- An extension may be declared only in the package that defines either the
  type or the contract. Coherence is checked across the complete dependency
  graph.
- A method call resolves to the unique visible contract implementation for
  the receiver type. `self` is an ordinary explicit parameter, normally
  borrowed as `&Self` or `&mut Self`; there are no implicit receiver modes.
- Free functions remain available; object-oriented class hierarchies are not
  required.

### 3.10 Closures, async, concurrency, and resources

Closures use `\x => expression`; multiple parameters use `\(x, y) => expr`,
and zero-parameter closures use `() => expression`. Parameter types are
inferred from context. Captures are explicit:

```nv
\[base, &settings](value) => value + base + settings.offset
```

Copy captures copy; owned non-Copy captures move. `&value` and `&mut value`
capture borrows subject to the same lifetime and aliasing rules as parameters.
A closure containing a borrow cannot outlive its referent. A closure without a
capture list has an empty capture set and cannot refer to outer local values.

Keep `async`/`await` with explicit structured task groups:

```nv
async shift synchronize():
    task_group:
        let upload: spawn upload_batch()
        await upload?
```

A task belongs to its group; leaving the group cancels unfinished children and
awaits their cleanup. The first child error cancels sibling tasks; the group
waits for cleanup before propagating that error. Explicit `await task?`
propagates a task's `Result` through the enclosing `shift`. Cancellation is a
distinct control outcome, not a `Result` error and not an ordinary catchable
failure; it propagates through task scopes.
An error or early return from the group body also cancels unfinished children
and waits for cleanup before propagating. Resources must be cleaned up on
success, error, cancellation, and early return.
Only async `shift` functions may use `await` or `spawn`; `spawn` is legal only
inside a `task_group`. The group itself always returns `Unit`. If child errors
race, the first observed by the scheduler is propagated after cleanup and
subsequent errors are retained as suppressed diagnostics.

Do not adopt the relational-rule option's implicit search or the event-first
option's implicit scheduler as core execution models.

### 3.11 Memory, unsafe code, and foreign interfaces

The selected direction is explicit ownership and borrowing for systems code.
Owned values move by default; scalar or explicitly `Copy` values copy.
Lifetimes are inferred, and references use `&T` and `&mut T`: there may be
multiple shared borrows or one exclusive mutable borrow. The language must
also describe native code and ABI boundaries. Carry forward these requirements
from the current language:

- Fixed-width integers, target-sized values, explicit raw pointers, and
  `unsafe` boundaries.
- A `layout: C` declaration directive for C-compatible `archetype` layout.
- `ffi` declarations for foreign functions and exported C-ABI functions.
- Library linkage is configured outside the declaration block.
- Documented ownership and lifetime rules for every pointer crossing an ABI.

Do not imply that raw pointers are safe, portable, or garbage-collected.
References are checked borrows; raw pointers and foreign calls require
`unsafe`. Create raw pointers explicitly with `&raw const value` or
`&raw mut value`, and only inside an `unsafe:` block. `&value` and
`&mut value` always create checked references, including when a raw pointer is
expected; there is no contextual conversion from a safe reference to a raw
pointer. Safe wrappers encode whether an argument is borrowed or ownership is
transferred. `ffi` alone marks declarations as using the C ABI; do not repeat
`extern "C"` or add a separate `C` marker. Library selection belongs in build
or package configuration, not on each declaration:

```nv
ffi:
    GetStdHandle(kind: Int) -> Handle

    derive add(a: Int, b: Int) -> Int:
        a + b
```

The `ffi` block declares foreign signatures; calling them still requires
`unsafe`. A C-layout archetype begins its body with `layout: C`:

```nv
archetype Point:
    layout: C
    x: Int
    y: Int
```

This is a declaration directive, not a field. Do not add `owned`, `borrow`,
`managed`, `weak`, or `unowned` as keywords unless a later syntax decision
needs them.

### 3.12 Global storage and deferred cleanup

Keep `const` for immutable global values. Typed initializers use `<-`; inferred
ones use the binding colon:

```nv
const ANSWER: Int <- 42
const VERSION: "1.0"
```

Mutable `static` storage is permitted only behind an `unsafe` access boundary.
`defer` registers cleanup for the current scope and runs in reverse
registration order on every exit, including early return and error
propagation, task cancellation, and panic. Deferred cleanup is synchronous
and cannot suspend or use `?`. If cleanup panics during a non-panic exit,
remaining cleanups still run during unwind; another panic aborts. If already
unwinding a panic, any cleanup panic aborts.

### 3.13 UI, models, and reactive values

UI syntax is a domain layer, not the core language's identity. Keep ordinary
Noctivue functions, values, routes, and effects usable without a UI runtime.
The selected UI package DSL uses `model`, `pulse`, `surface`, and `bind`:

- `model`: owned mutable UI state and its lifecycle.
- `pulse`: a pure derived value that updates when dependencies change.
- `surface`: a typed UI component/view description.
- `bind`: the explicit connection from a root surface to a platform window or
  host.

These names are not core reserved words. UI packages provide typed, hygienic,
declarative syntax expansion; arbitrary general-purpose user macros are not
part of this proposal. Event handlers are serialized; writes made by one
handler commit as a transaction, then affected pulses recompute once against
the committed state. If a handler fails before commit, all its writes roll
back, no dependent pulses recompute from those writes, and the failure is
reported to the host. This transaction covers model state only; external I/O
or other effects cannot be rolled back and must not be presented as atomic.

The selected `state` spelling means only a closed sum type in the core
language. UI-owned mutable state is represented by `model`, avoiding an
overloaded core meaning.

The UI DSL keeps the LanePulse forms:

```nv
model Counter:
    value: 0

pulse doubled(s: Counter) -> Int:
    s.value * 2

surface CounterView(s: Counter):
    label("{doubled(s)}")

bind CounterView(Counter):
    window("Counter")
```

The UI package manifest registers one syntax provider and the exact forms it
supplies. The provider can expand only those forms into typed core/UI
intermediate nodes; it cannot emit arbitrary source text or introduce names
outside hygienic expansion scopes. Expansion is deterministic and has no
filesystem or network access. Type checking runs after expansion; diagnostics
point to the source form and include the provider expansion trace.

`model` state is created when its owning surface is mounted and disposed when
the root `bind` is removed. A UI callback may retain only captures whose
lifetimes cover that mounted model. Handlers for a mounted model run one at a
time; newly arriving events queue until the active transaction commits or
rolls back. A successful transaction commits all writes at once, then affected
`pulse` nodes recompute in dependency order exactly once. A dependency cycle
is a compile-time error.

## 4. Keyword and spelling inventory

This is a proposed inventory, not a reservation request. “Keep” means retain
the concept, not necessarily its exact spelling.

| Status | Words / symbols | Proposed purpose |
|---|---|---|
| Contextual core form | `archetype` | Product data type with named fields |
| Contextual core form | `state` | Closed tagged union; distinct from UI `model` state |
| Define/reuse reserved word | `derive` | Pure computation; already reserved by the lexer |
| Contextual core form | `shift` | Effect-capable computation |
| Contextual core form | `route` | Finite ordered value decision |
| Contextual core form | `otherwise` | Final fallback route row |
| Keep selected direction | `let`, `var` | Immutable and mutable local bindings |
| Keep selected direction | `if`, `else`, `for`, `in`, `while`, `loop`, `break`, `continue`, `return` | Structured control flow |
| Keep selected direction | `import`, `as`, `unsafe`, `async`, `await` | Modules, import aliases, safety, structured concurrency |
| Remove from surface | `export`, `pub` | Top-level declarations are public by default; use `private` for module internals |
| Contextual core form | `private` | Hide a module-level declaration from importers |
| Contextual core form | `contract`, `extend` | Behavioral interface and its implementation |
| Contextual core form | `alias` | Type alias declaration |
| Contextual directive | `layout` | `layout: C` as the first item in an `archetype` body |
| Remove from surface | `where`, `type` | Inline bounds and `alias` replace them |
| Remove/replace from surface | `fn`, `struct`, `enum`, `match`, `trait`, `impl`, implicit bare declarations | Replaced by explicit role words, `route`, `contract`, and `extend` |
| UI package DSL only | `model`, `pulse`, `surface`, `bind` | Typed, hygienic declarative syntax expansions; not core keywords |
| Keep for structured concurrency | `spawn`, `task_group` | Spawn child tasks within an explicit scope |
| Keep selected systems forms | `const`, `static`, `defer` | Immutable constants, unsafe-only mutable global storage, and scope cleanup |
| Contextual core form | `ffi` | Foreign function declarations using the C ABI; link inputs in package `integration.link` |
| Remove from surface | `extern` | Replaced by the `ffi` declaration form |
| Defer pending semantics | `actor`, `task`, `managed`, `weak`, `unowned`, `yield`, `macro`, `operator`, `reflect`, `native`, `protocol` | Existing reserved names or future systems features |
| Do not reserve for the selected borrow syntax | `owned`, `borrow` | References use `&T` / `&mut T`; ownership does not need these words initially |

The lexer already recognizes a number of words whose public semantics are
missing or incomplete. Before implementation, every spelling must be checked
against current identifiers, packages, generated highlighting, and migration
diagnostics. The workspace already uses several proposed role words as
identifiers (for example `state` locals and fields, `route` functions, and
`layout`/`contract` module paths). These words therefore remain contextual
forms, not globally reserved identifiers. Do not add another keyword inventory
by hand.

## 5. Operators and punctuation

| Form | Proposed role |
|---|---|
| `:` | Type/value field separators, body opener, binding/update separator, route result separator |
| `<-` | Explicitly typed local initializer and parameter-default separator |
| `=>` | Closure body separator |
| `\` | Closure introducer |
| `==`, `!=`, `<`, `<=`, `>`, `>=` | Comparisons; `==` is never assignment |
| `|>` | Lowest-precedence, left-associative call composition; insert the value as the first argument |
| `?` | Explicit `Option` / `Result` propagation |
| `??` | Lazy `Option` fallback |
| `->` | Function result type arrow |
| `.` | Field and member access |
| `::` | Module qualification |
| `=` | Removed from source syntax; `==` remains equality |

Precedence, associativity, newline continuation, and whitespace rules for every
operator belong in the final EBNF and examples. No operator should acquire an
implicit effect, concurrency, or error-recovery meaning.

## 6. Density, blocks, and formatting

Keep the three named levels:

```nv
# Minimal: infer nonessential detail, one clear expression.
derive twice(n): n * 2

# Compact: typed signature and one-line body.
derive twice(n: Int) -> Int: n * 2

# Expanded: explicit steps and room for comments.
derive twice(n: Int) -> Int:
    let doubled: n * 2
    doubled
```

These must parse to the same declaration/behavior when they express the same
types and computation. Density must never change purity, effect, evaluation
order, state ownership, or route exhaustiveness.

Selected style rules:

- Indentation is the normal expanded block form; four spaces, no mixed tabs.
- A compact body contains one expression or one deliberately short control
  form.
- Semicolons separate statements only inside explicit brace blocks.
- Braces remain an alternate block boundary with identical semantics and no
  indentation-dependent behavior inside.
- The formatter preserves the requested density, using expanded form when
  necessary for clarity or when no density preference is specified.
- Comments and documentation comments attach to the same syntax nodes in all
  density forms.

The formatter must not silently transform a pure computation into an effectful
one or discard
distinctions that change the parsed program.

## 7. Diagnostics and source tooling

The design must make invalid programs easy to explain. Required diagnostic
families:

- Missing, misplaced, or ambiguous colons, with the expected role identified.
- Missing route fallback/coverage, unreachable rows, and invalid guard types.
- A `derive` calling an effectful function or observing mutable external state.
- A `?` used where the enclosing return type cannot receive that error/absence.
- Invalid mutation of immutable or inaccessible state.
- Ambiguous variant constructors, methods, imports, or type names.
- Invalid unsafe/FFI use with the source boundary identified.
- Invalid density shorthand with a suggested expanded form.

Compiler diagnostics should define the truth. Formatter, LSP, VS Code
highlighting, snippets, and website examples must consume or test against the
same keyword/grammar inventory. A parser recovery strategy and diagnostic
wording guide are part of the implementation specification, not this design
proposal.

## 8. Compatibility and rollout

Selected direction: after the redesigned core and supporting tools are ready,
use a converter/report to migrate all `.nv` files, then drop the old grammar.
Do not keep a legacy parser mode or silently parse both grammars with different
meanings in one file.

Before migration:

1. Approve the design and publish a complete grammar/semantics spec.
2. Implement compiler parsing, resolution, types, effects, diagnostics, and
   lowering.
3. Update formatter, LSP, syntax highlighting, snippets, and docs.
4. Test representative old and new programs and provide explicit conversion
   diagnostics/tooling.
5. Migrate `.nv` code in controlled batches only after the toolchain gate.

Use a converter/report for the all-source migration; do not add an old-grammar
parser mode to the new compiler. Remove old grammar support at the cutover
after the toolchain is ready and all `.nv` files are migrated.

## 9. Review corpus required before approval

LanePulse is necessary but insufficient. The companion
`trial/noctivue_language_example_corpus.md` supplies proposed examples for
each category below. Approve the proposal only after a reader can determine
the syntax tree and behavior for every example:

1. A pure geometry library with product and choice types, generics, and
   exhaustive routes.
2. A file-processing CLI with modules, imports, errors, loops, and effects.
3. A native systems example with pointers, layout, ownership, and C ABI.
4. A callback-heavy UI example with state, derived values, event handlers, and
   mounting.
5. A generic collection transform using closures and pipelines.
6. Programs that demonstrate `Option`, `Result`, explicit recovery, and
   invalid propagation.
7. Minimal, compact, and expanded forms of the same functions and decisions.
8. Negative examples for ambiguous types, nonexhaustive routes, invalid
   mutation, effects inside `derive`, and malformed blocks.

Each example must be labeled proposed, approved, or rejected, and must not be
described as compiler-valid until the implementation exists.

## 10. Core grammar and parser contract

This section is the proposed normative grammar baseline. `IDENT`, `LITERAL`,
`INTEGER`, `BACKSLASH`, `NEWLINE`, `INDENT`, and `DEDENT` are lexical/layout
tokens. Bracketed items are optional; braces group alternatives; braces
followed by `*` mean zero or more; braces followed by `+` mean one or more.
`suite(X)` is parameterized EBNF shorthand: it accepts one or more `X` items
separated by layout newlines, or by newlines/semicolons inside explicit braces.
This grammar describes the selected surface, not the current compiler.

### 10.1 Layout and blocks

- Source is UTF-8. `#` starts a line comment; `##` documents the following
  declaration. A logical line ends at a newline unless it is inside
  `()`, `[]`, or `{}`, or the preceding token is an infix operator, comma,
  member-access separator, closure arrow, or return-type arrow that requires
  a right operand.
- A block opens with `:` followed by either one same-line expression or a
  newline and an indented suite. The suite is terminated by a dedent.
- Indented suites use four spaces per level; tabs and mixed indentation are
  errors. Blank lines and comments do not alter indentation.
- `{ ... }` is an equivalent explicit block form. Inside braces, statements
  are separated by newlines or semicolons. Semicolons are not allowed to
  combine statements in indentation blocks.
- A newline after a complete expression ends it. To continue an expression
  outside delimiters, put the continuing operator at the end of the previous
  line; a leading operator on the next line does not continue the expression.
- Blocks evaluate to their final expression. A block with no final value
  evaluates to `Unit`. A declaration's body must satisfy that declaration's
  result type.

### 10.2 EBNF

```ebnf
file             = { NEWLINE | import_decl }, { declaration | NEWLINE }, EOF ;
import_decl      = "import", module_path, [ "as", IDENT ], NEWLINE ;

declaration      = [ "private" ],
                   ( archetype_decl | state_decl | function_decl
                   | contract_decl | extend_decl | alias_decl
                   | const_decl | static_decl | ffi_decl
                   | registered_ui_declaration ) ;

archetype_decl   = "archetype", IDENT, [ type_params ], ":", type_body ;
type_body        = suite( archetype_item ) ;
archetype_item   = layout_directive | field_decl ;
layout_directive = "layout", ":", "C" ;
field_decl       = IDENT, ":", type ;

state_decl       = "state", IDENT, [ type_params ], ":",
                   suite( state_variant ) ;
state_variant    = IDENT, [ "(", [ payload_fields ], ")" ] ;
payload_fields   = payload_field, { ",", payload_field } ;
payload_field    = IDENT, ":", type ;

function_decl    = function_kind, IDENT, [ type_params ],
                   "(", [ parameter_list ], ")", [ "->", type ], ":",
                   function_body ;
function_kind    = "derive" | [ "async" ], "shift" ;
function_body    = expression, line_end | suite( block_item ) ;
parameter        = [ "var" ], IDENT, ":", type, [ "<-", expression ] ;

contract_decl    = "contract", IDENT, [ type_params ], ":",
                   suite( method_signature ) ;
method_signature = IDENT, "(", [ parameter_list ], ")",
                   [ "->", type ] ;
extend_decl      = "extend", type, "with", type, ":",
                   suite( method_decl ) ;
method_decl      = IDENT, "(", [ parameter_list ], ")",
                   [ "->", type ], ":", function_body ;
alias_decl       = "alias", IDENT, [ type_params ], ":", type, line_end ;
const_decl       = "const", IDENT, ":", [ type, "<-" ], expression, line_end ;
static_decl      = "static", IDENT, ":", type, "<-", expression, line_end ;

ffi_decl         = "ffi", ":", suite( ffi_item ) ;
ffi_item         = foreign_signature | ffi_export ;
foreign_signature = IDENT, "(", [ parameter_list ], ")",
                    [ "->", type ] ;
ffi_export       = ( "derive" | "shift" ), IDENT, [ type_params ],
                   "(", [ parameter_list ], ")", [ "->", type ], ":",
                   function_body ;

suite(X)         = NEWLINE, INDENT, X, { NEWLINE, X }, NEWLINE, DEDENT
                 | "{", X, { separator, X }, [ separator ], "}" ;
separator        = NEWLINE | ";" ;
block_item       = statement | expression | registered_ui_item ;

statement        = binding | update | if_expr | loop_stmt | route_expr
                 | return_stmt | "break" | "continue" | defer_stmt
                 | task_group | unsafe_block ;
unsafe_block     = "unsafe", ":", function_body ;
binding          = ( "let" | "var" ), IDENT, ":",
                   ( type, "<-", expression | expression ) ;
update           = assignable, ":", expression ;
if_expr          = "if", expression, ":", function_body,
                   { "else", "if", expression, ":", function_body },
                   [ "else", ":", function_body ] ;
loop_stmt        = "while", expression, ":", function_body
                 | "for", pattern, "in", expression, ":", function_body
                 | "loop", ":", function_body ;
route_expr       = "route", expression, ":",
                   suite( route_row ) ;
route_row        = pattern, [ "if", expression ], ":", function_body
                 | "otherwise", ":", function_body ;
return_stmt      = "return", [ expression ] ;
task_group       = "task_group", ":", suite( block_item ) ;
defer_stmt       = "defer", expression
                 | "defer", ":", function_body ;

closure          = BACKSLASH, [ capture_list ], closure_params,
                   "=>", expression ;
capture_list     = "[", [ capture, { ",", capture }, [ "," ] ], "]" ;
capture          = [ "&", [ "mut" ] ], IDENT ;
closure_params   = IDENT | "(", [ closure_param_list ], ")" ;
closure_param_list = closure_param, { ",", closure_param }, [ "," ] ;
closure_param    = [ "var" ], IDENT, [ ":", type ] ;

pattern          = literal | IDENT | "_"
                 | record_pattern
                 | qualified_variant, [ "(", [ pattern_fields ], ")" ] ;
record_pattern   = type_path, "(", [ pattern_fields ], ")" ;
qualified_variant = type_path, ".", IDENT ;
pattern_fields   = [ IDENT, ":", pattern,
                     { ",", IDENT, ":", pattern }, [ "," ] ] ;

type_params      = "[", type_param, { ",", type_param }, "]" ;
type_param       = IDENT, [ ":", type ] ;
parameter_list   = parameter, { ",", parameter }, [ "," ] ;
type             = type_path, [ "[", type_list, "]" ]
                 | "&", [ "mut" ], type
                 | "*", ( "const" | "mut" ), type
                 | "[", type, "]"
                 | "[", type, ";", INTEGER, "]"
                 | "(", [ type_list ], ")", [ "->", type ] ;
expression       = pipeline ;
pipeline         = fallback, { "|>", pipeline_target } ;
pipeline_target  = qualified_name, [ "(", [ argument_list ], ")" ] ;
fallback         = logical_or, [ "??", fallback ] ;
logical_or       = logical_and, { "||", logical_and } ;
logical_and      = bit_or, { "&&", bit_or } ;
bit_or           = bit_xor, { "|", bit_xor } ;
bit_xor          = bit_and, { "^", bit_and } ;
bit_and          = equality, { "&", equality } ;
equality         = comparison, [ ( "==" | "!=" ), comparison ] ;
comparison       = range, [ ( "<" | "<=" | ">" | ">=" ), range ] ;
range            = shift, [ ( ".." | "..=" ), shift ] ;
shift            = additive, { ( "<<" | ">>" ), additive } ;
additive         = multiplicative, { ( "+" | "-" ), multiplicative } ;
multiplicative   = cast, { ( "*" | "/" | "%" ), cast } ;
cast             = unary, { "as", type } ;
unary            = unary_operator, unary | postfix ;
unary_operator   = "-" | "!" | "~" | "&" | ( "&", "mut" )
                 | ( "&", "raw", ( "const" | "mut" ) ) | "*"
                 | "await" | "spawn" ;
postfix          = primary, { postfix_suffix } ;
postfix_suffix   = ( "." | "::" ), ( IDENT | INTEGER )
                 | "(", [ argument_list ], ")"
                 | "[", expression, "]" | "?" ;
primary          = literal | qualified_name | closure
                 | route_expr | if_expr | list_literal | tuple_literal
                 | "(", ")" | "(", expression, ")" ;
qualified_name   = IDENT, { "::", IDENT } ;
argument_list    = argument, { ",", argument }, [ "," ] ;
argument         = [ IDENT, ":" ], expression ;
type_list        = type, { ",", type } ;
expression_list  = expression, { ",", expression }, [ "," ] ;
list_literal     = "[", [ expression_list ], "]" ;
tuple_literal    = "(", expression, ",", expression, { ",", expression },
                   [ "," ], ")" ;
module_path      = IDENT, { "::", IDENT } ;
type_path        = IDENT, { "::", IDENT } ;
assignable       = IDENT, { ( ".", IDENT | "[", expression, "]" ) } ;
line_end         = NEWLINE | EOF ;
registered_ui_declaration = provider_defined_declaration ;
registered_ui_item = provider_defined_block_item ;
```

`suite(X)` means one or more `X` items with layout newlines between them, or
with newlines/semicolons inside braces. `type_list`, `parameter_list`,
`argument_list`, `line_end`, and `literal` have their ordinary
comma-separated/token-class meanings. The package-registered UI syntax provider
supplies `provider_defined_declaration` and `provider_defined_block_item`;
unregistered UI names are syntax errors, not fallback core declarations.
Identifiers, numeric literals, and string/character literal forms retain the
current lexer rules; keywords are lowercase and case-sensitive. The new role
words in §4 are contextual, not globally reserved: the parser recognizes them
only in their declaration, directive, or route-row positions. In identifier
positions (including names after `.` and `::`, imports, and declared names),
they remain identifiers. `#` starts a line comment and `##` documents the
following declaration. Comments do not affect indentation. Audit existing
keyword spellings and contextual parsing against current identifiers in §4.
A `type_body` suite contains at least
one item; its optional `layout: C` directive, if present, is first and occurs
once.

### 10.3 Disambiguation, precedence, and recovery

- At module scope, a contextual role spelling starts a declaration only when
  the following tokens match that declaration's prefix; otherwise it remains
  an identifier where the grammar expects a name. `let`/`var` starts a
  binding. An assignable expression followed by `:` is an update.
- The newly proposed declaration words are recognized contextually at the
  start of a declaration; `private` is contextual only as a declaration
  modifier. `route` starts a route expression only when the following syntax
  contains its scrutinee and body colon. `layout: C` is recognized only as the
  first archetype item, so a field named `layout` cannot occupy that position.
  `otherwise` is recognized only as a final route row. Elsewhere these
  spellings parse as identifiers, including in module paths and member access.
- In `let name: Type <- value`, `<-` unambiguously separates the type and
  initializer. In `let name: value`, the colon introduces an inferred value.
  `:` is never an argument-call operator; named arguments require parentheses,
  as in `send(path: file)`.
- In a declaration or control header, the final colon opens the body. In a
  route row, the colon follows the pattern and optional pure guard. In an
  archetype or function signature, a colon follows each field/parameter name
  and introduces its type.
- `otherwise` is permitted once and only as the final unguarded route row.
  Otherwise the compiler must prove exhaustiveness. `_` is a pattern wildcard
  for ignored payloads, not a fallback row.
- The operators bind from highest to lowest as follows:

  | Level | Operators |
  | --- | --- |
  | 1 | `.` `::` calls `()` indexing `[]` postfix `?` `as` |
  | 2 | unary `-` `!` `~` `&` `&mut` `*` |
  | 3 | `*` `/` `%` |
  | 4 | `+` `-` |
  | 5 | `<<` `>>` |
  | 6 | `..` `..=` |
  | 7 | `<` `<=` `>` `>=` |
  | 8 | `==` `!=` |
  | 9 | bitwise `&` |
  | 10 | bitwise `^` |
  | 11 | bitwise `|` |
  | 12 | `&&` |
  | 13 | `||` |
  | 14 | `??` |
  | 15 | `|>` |

  Binary operators are left-associative except comparisons/ranges, which are
  non-associative, and `??`, which is right-associative. `??` is lazy and
  accepts `Option` only. `|>` inserts the left value as the first argument of
  the right call; it is left-associative and does not change evaluation order.
  `?` is postfix propagation.
- On a syntax error, preserve the diagnostic span and resume at the next
  newline at the same or shallower indentation, a matching `}`, or a `;` in a
  brace block. Recovery must consume input or terminate, and must not emit
  duplicate follow-on errors for the same malformed construct.

### 10.4 Resolved semantic edges

- Top-level declarations are public by default to importers; `private`
  declarations are visible only in their defining module. Package dependency
  configuration still controls which packages may be imported. This initial
  visibility rule is module-level; fields and state payloads inherit the
  visibility of their containing type, with no field-level visibility marker.
- A contract contains signatures only. Generic contract constraints dispatch
  statically; v1 has no associated types, specialization, or dynamic contract
  objects. At most one extension implements a given type/contract pair.
  Extensions are permitted only in the package defining the type or contract.
- `layout: C` is the first directive in an archetype body. It is not a field
  and selects C field ordering, alignment, and representation rules.
- `ffi:` declares C-ABI functions. A signature without a body imports a foreign
  function; a `derive` or `shift` declaration with a body exports a Noctivue
  function. The visibility modifier on an `ffi:` block applies to all its
  members; use separate blocks for different visibility. Neither form uses an
  `export` marker. Link libraries, search paths, and allowed flags are listed
  in the package manifest's `integration.link` block, never per declaration.
  Foreign calls and raw-pointer operations require `unsafe`; safe wrappers
  state whether values are borrowed or moved across the boundary. Only
  ABI-safe scalars, C-layout archetypes, and raw pointers may cross directly;
  `String`, `List`, `Option`, `Result`, and other managed values must be
  translated by a safe wrapper. Every raw pointer contract documents
  nullability, alignment, validity duration, aliasing, and whether ownership
  is borrowed or transferred. A wrapper must not infer ownership from a raw
  pointer's type alone.
- `null` is a raw-pointer-only literal and requires a pointer type context.
  Use `Option.None` for absence; null does not implicitly convert to `Option`.
- `static` declares mutable module storage and requires a typed, compile-time
  initializer. Every read or write must occur inside `unsafe:`. `const` is
  immutable and needs no unsafe access. Concurrent unsynchronized access to a
  `static` is a data race; safe APIs must provide synchronization. A `defer`
  body runs synchronously in LIFO order for each exited lexical scope,
  including error, cancellation, and panic; it cannot suspend or use `?`.
  If a cleanup panics during a non-panic exit, remaining cleanups run during
  unwind and another panic aborts. If already unwinding a panic, any cleanup
  panic aborts:

  ```nv
  static hits: Int <- 0

  shift record_hit():
      unsafe:
          hits: hits + 1
      defer:
          flush_metrics()
  ```
- `derive` is pure: it cannot perform I/O, mutate shared state, or call a
  `shift`; `shift` may call either function kind. Route rows are tested in
  order, guards must be pure, and guarded rows do not establish exhaustiveness.
- A task group returns `Unit`. The first child error observed by the scheduler
  cancels siblings, all children complete cleanup, and then that error
  propagates. Cancellation is separate control flow, not `Option`/`Result`;
  leaving a group cancels any unfinished child and waits for cleanup.
- A UI handler's writes are tentative until the handler succeeds. Failure
  rolls back all writes and skips pulse recomputation for those writes.
  Successful writes commit together; dependent pulses recompute once against
  the committed state. External effects are not rolled back. UI syntax
  expansion remains package-provided, typed, hygienic, declarative, and not
  general-purpose macro expansion.

## 11. Final review and approval gate

The decisions in §2 and semantic rules in §10 are the selected proposal. Before
implementation, review `trial/noctivue_language_example_corpus.md` and
`trial/noctivue_language_converter_coverage.md`, resolve any contradictions
they expose, and explicitly approve the complete spec. They are design
artifacts only; no example is compiler-valid until the implementation exists.
