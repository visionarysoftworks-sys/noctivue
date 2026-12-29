# Noctivue: Five Whole-Language Style Alternatives

Status: design exploration. All examples are conceptual and non-compilable.
No option is selected. Preserving variable density is a
required invariant for every option below.

## Why Noctivue looks this way today

The documented reason for colon-first blocks is **density**:

* The README promises, “Write it short. Write it all out. Same language.”
* The public introduction and writing-styles guide describe minimal,
  compact, and expanded forms as the same program, AST, and runtime.
* The implemented function-body parser expects a colon, then accepts an
  inline statement, an indented block, or a brace-delimited block. Braces
  suspend indentation tracking; they do not remove the required colon.

So the colon is not merely decorative punctuation: it enables the compact
one-line form and the indentation-based expanded form under one grammar. This
is a real, documented design goal.

Your comparison with Rust is also fair. Most other visible forms—`fn`,
`struct`, `enum`, `let`, `match`, `->`, `::`, generic brackets, and much of
the operator vocabulary—are familiar to Rust programmers. The repository
documents the density goal, but I found no surviving design record that
explains why the rest of the surface stayed so Rust-familiar or whether a
stronger visual identity was considered. The best explanation is an inference:
the design changed block presentation while keeping familiar typed-language
syntax to reduce the learning cost. That inference is not recorded as a
confirmed decision.

The density feature also has a cost. The current guide documents cases where
compact colons are ambiguous and require parentheses or expansion, optional
declaration keywords that rely on capitalization, and a distinction between
statement-style `if`/`match` and ordinary expressions. A new style should be
judged on its complete grammar and error behavior, not on one attractive
function example.

## Common assumption for the estimates

Each option is a whole-language surface, not just a new block delimiter. The
estimates below assume Noctivue keeps its current core semantics and that the
new parser can lower into the existing AST/HIR/NIR. Under that assumption,
most runtime and backend code can stay unchanged.

Every option still requires updating the lexer/parser, grammar tests,
diagnostics, `noct fmt`, language-server completion and errors, syntax
highlighting, documentation, examples, standard-library sources, test
fixtures, and package sources. Every `.nv` program must be migrated or kept
working by an explicit compatibility mode. A formatter alone cannot safely
convert every old construct.

The relative effort labels are scope estimates, not calendar promises.

## Required invariant: variable density

None of these options is allowed to trade away Noctivue's key density feature.
Each must support:

* **Minimal:** one obvious expression or action with no unnecessary wrapper.
* **Compact:** a short declaration or body that keeps a small idea on one
  line.
* **Expanded:** names, branches, and steps get separate lines and explicit
  structure.

All three forms must produce the same AST and behavior when they express the
same program. Density is a writing/formatting choice, never a different
runtime mode. Each option below shows how its grammar would preserve that
ladder.

## Option 1: End-marked structured language

**Identity:** blocks are opened by `do` and closed with the proposed
Noctivue-specific `seal`; indentation is for display, not meaning. Explicit
terminators make the program outline clear.

```noct
module geometry

shape Point do
    x is Int
    y is Int
seal

weave manhattan(point Point) gives Int do
    abs(point.x) + abs(point.y)
seal

noct main do
    keep point = Point(x 3, y 4)
    println(manhattan(point))
seal
```

**Density ladder for the same function:** minimal
`weave twice(n Int) gives Int = n * 2`; compact
`weave twice(n Int) gives Int do n * 2 seal`; expanded:

```noct
weave twice(n Int) gives Int do
    keep doubled = n * 2
    doubled
seal
```

One-expression forms need no terminator; compact and expanded blocks use
`do`/`seal`.

**What it would take:** replace indentation-derived block boundaries with
explicit terminator parsing; define how `seal` associates with `if`, `route`,
loops, functions, and types; update formatter and diagnostics to find missing
or mismatched terminators. Existing expression and type semantics can remain.

**Scope:** medium. It is the most conservative full-language change: the
parser and all source must migrate, but the AST and backends need not change.

**Trade-off:** visible nesting and straightforward generated code; more
closing keywords and a more verbose feel. A formatter must prevent deeply
nested `end` lines from becoming noisy.

## Option 2: Equation-and-pattern language

**Identity:** functions are equations, types are written as definitions, and
pattern matching is the normal way to branch. The style is expression-led
rather than statement/block-led.

```noct
module Geometry

shape Point = { x Int, y Int }

manhattan : Point gives Int
manhattan (Point x y) = abs x + abs y

describe : Int gives String
describe n = route n of
    0  => "origin"
    42 => "answer"
    _  => "other"

noct main gives Unit =
    Point 3 4 |> manhattan |> show |> println
```

**Density ladder for the same function:** minimal `twice n = n * 2`; compact
`twice n takes Int gives Int = n * 2`; expanded:

```noct
twice n takes Int gives Int =
    keep doubled = n * 2
    in doubled
```

**What it would take:** introduce equation-style function declarations,
pattern arguments, an explicit case grammar, and a consistent expression
model. Decide whether functions are curried or retain tupled arguments.
Separate type signatures from definitions and update formatter, name
resolution, and diagnostics for equations and non-exhaustive patterns.

**Scope:** medium-high. If kept as syntax that lowers to current function and
`match` nodes, backends stay stable. Making all control flow expression-based
would also touch AST, type checking, and compiler error paths.

**Trade-off:** compact composition and strong type-directed structure; less
familiar to imperative programmers, and beginners must learn equations,
pattern cases, and function composition together.

## Option 3: Uniform prefix-tree language

**Identity:** every construct is a parenthesized form with its operation
first. Types, declarations, calls, and control flow all follow one structural
rule; indentation and brace meaning disappear.

```noct
(module Geometry
  (shape Point (x Int) (y Int))

  (weave manhattan ((point Point)) Int
    (+ (abs (. point x))
       (abs (. point y))))

  (noct main () Unit
    (println
      (show
        (manhattan (Point 3 4)))))
)
```

**Density ladder for the same function:** minimal
`(weave twice (n) (* n 2))`; compact
`(weave twice ((n Int)) Int (* n 2))`; expanded:

```noct
(weave twice
  ((n Int))
  Int
  (* n 2))
```

The forms lower to the same function; the minimal form infers its types.
Parentheses, not indentation or semicolons, determine structure.

**What it would take:** replace most token-level grammar with a reader for
balanced forms, then parse form heads into the existing AST. Build a
canonical formatter, source maps, and editor indentation/selection behavior
for deeply nested forms. If macros are ever added, their shape and safety
model would need separate design.

**Scope:** high migration and tooling effort, low-to-medium semantic effort.
The parser itself can be small, but every source file and much of the
developer experience changes.

**Trade-off:** consistent structure is easy for tools to parse and transform;
large expressions become punctuation-heavy and harder for many readers to
scan.

## Option 4: Pipeline-and-flow language

**Identity:** programs are named flows of values through typed stages.
Pipelines, branching, error recovery, and effects have explicit forms; ordinary
function composition is visually central.

```noct
module Geometry

shape Point = { x Int, y Int }

weave abs_x(point Point) gives Int = abs(point.x)
weave add_abs_y(x Int, point Point) gives Int = x + abs(point.y)
weave manhattan(point Point) gives Int =
    point |> abs_x |> add_abs_y(point)

noct main gives Unit =
    Point(x 3, y 4)
    |> manhattan
    |> show
    |> println
```

**Density ladder for the same function:** minimal
`weave twice(n) = n * 2`; compact
`weave twice(n Int) gives Int = n * 2`; expanded:

```noct
weave twice(n Int) gives Int do
    n * 2
seal
```

**What it would take:** specify the pipeline operator's precedence, stage
inputs/outputs, branching, loops, errors, async work, and side effects. A
simple `value |> f` can lower to a call, but a true flow model needs type
checking and diagnostics across graph edges and explicit rules for failure and
parallel stages. For the proposed pipeline form, a stage receives the previous
stage's value as its first input; any additional inputs stay explicit.

**Scope:** high if flow is the whole programming model; medium-high if it is
just syntax sugar over calls. A sugar-only design risks looking like a thin
operator addition rather than a new identity.

**Trade-off:** data transformation and UI event pipelines can read clearly;
branch-heavy algorithms, mutation, resource lifetimes, and debugging stage
boundaries need careful treatment.

## Option 5: Concatenative stack language

**Identity:** values flow through a typed stack, and programs compose words.
Function signatures describe stack effects instead of named parameters and
return types.

```noct
shape Point (x Int, y Int)

: manhattan ( Point -- Int )
    dup x abs
    swap y abs
    +
;

: main ( -- Unit )
    3 4 Point manhattan show println
;
```

**Density ladder for the same stack transformation:** minimal `dup +`, with
the stack effect inferred as `(Int -- Int)`; compact
`: twice (Int -- Int) dup + ;`; expanded:

```noct
: twice (Int -- Int)
    dup
    +
;
```

**What it would take:** define stack effects as part of the type system;
specify local names, records, branches, loops, errors, recursion, ownership,
and resource management in stack terms; then change type checking and likely
HIR/NIR lowering. Existing function-based ABI and callback interfaces would
need adapters or a new contract. All language tools and libraries would be
rewritten.

**Scope:** very high. This is a programming-model replacement, not a
parser-only syntax change.

**Trade-off:** unusually compact composition and a strong identity; a steep
learning curve, weaker local reasoning for long stack transformations, and a
large mismatch with the current named-value, typed-record, and UI-component
work.

## Proposed Noctivue keyword vocabulary

These are candidate Noctivue-reserved words, not accepted decisions.
“Exclusive” means assigned a deliberate Noctivue meaning and reserved in
Noctivue; it is not a claim that no other language has ever used the same
English spelling. Each word must name a useful, checkable concept rather than
replace a familiar keyword only for branding.

| Candidate | Proposed meaning | Why it may earn a keyword |
| --- | --- | --- |
| `shape` | Declare a product type with named fields and a typed constructor. | Makes data layout clear without borrowing `struct`. |
| `choice` | Declare a closed set of tagged alternatives, including payloads. | Gives sum types a readable Noctivue term and enables exhaustive handling. |
| `route` | An exhaustive, expression-valued dispatch over a `choice`, `Result`, or other tagged value. | Improves on the current statement-only `match` limitation and can reject missing cases at compile time. |
| `weave` | Declare or compose a typed sequence of transformations; adjacent stage types must line up. | Gives the flow style a named core operation without hiding stage types. |
| `mend` | Handle selected `Result`/`Option` failure cases and preserve unhandled failures explicitly. | Offers typed recovery without broad exception-catching or success-shaped fallbacks. |
| `seal` | Close the nearest explicitly opened declaration or control region in the end-marked style. | Enables clear unmatched-opener diagnostics without relying on indentation. |
| `keep` | Bind a named immutable local value, with inferred or checked type and defined shadowing rules. | Gives local binding a concise, domain-specific form. |
| `noct` | Mark the executable entry declaration; the compiler validates its signature and permits one entry per executable package. | Makes startup explicit instead of relying on a magic `main` name. |

The proposed concepts can be spelled differently in each style while keeping
the same semantics: `route` could be a prefix form in the tree style, an
equation/case form in the functional style, or a branch node in a flow graph.
The spelling should not force a different type or error model.

Adding any of these words changes the reserved-word set and can break existing
identifiers. Before adoption, check current parser, standard library, and
package sources for collisions; offer a migration diagnostic or alias period
if compatibility is required.

## Comparison

| Style | Main identity | Runtime changes if semantics stay fixed | Relative full migration | Biggest risk |
| --- | --- | --- | --- | --- |
| End-marked | Explicit `do`/`seal` structure | None expected | Medium | Verbosity and terminator noise |
| Equation/pattern | Definitions and cases as equations | None expected unless expression semantics expand | Medium-high | Learning curve and type-system scope |
| Prefix-tree | Uniform parenthesized forms | None expected | High tooling/source rewrite | Readability of large forms |
| Pipeline/flow | Typed value stages | None if desugared; substantial if graph semantics | Medium-high to high | Poor fit for branching/effects |
| Concatenative | Typed data stack | High | Very high | Accessibility and ecosystem migration |

## Migration policy whichever style is chosen

1. Write a normative grammar and a small reference parser before changing
   application code.
2. Decide whether old syntax is removed in one pre-1.0 migration or supported
   temporarily behind an explicit syntax-version setting. Do not silently mix
   incompatible grammars within a file.
3. Build an AST-equivalence corpus so each old program and its translated
   form preserve types, control flow, diagnostics, and runtime behavior.
4. Ship a source converter and formatter, migrate the compiler/runtime
   self-hosting surface, standard library, packages, examples, fixtures, and
   documentation, then remove legacy parsing only after the migration gate.

The compiler/runtime, CLI commands, native ABI, and UI rendering backends can
remain stable only if the style is a surface-syntax change. Options 4 and 5
can cross that boundary if their distinctive model is implemented
semantically instead of desugared.

## Relationship to the rejected UI Draft 2

The previous UI Draft 2 proposed a generic nested `View`/`Column`/`Button`
tree and generic theme/state/action placeholders. The user rejected it. It
should not be treated as a design decision or used to constrain a new UI
authoring draft. The UI syntax should be reconsidered after the language
style direction and the specific Draft 2 objection are understood.

## Design checks before selecting a style

Score each candidate against:

* one-line, compact, and fully expanded code without hidden semantic changes;
* readable types, errors, control flow, and UI descriptions in ordinary use;
* compiler diagnostics, formatting, IDE navigation, and generated code;
* Noctivue's native-first and real-browser web targets;
* how existing `.nv` code and packages can migrate.

No calendar estimate or style selection is made here.
