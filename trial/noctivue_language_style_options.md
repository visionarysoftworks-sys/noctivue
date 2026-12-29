# Noctivue: Ten Cleaner Language Visual Directions

Status: design exploration. These are proposals, not compiler syntax or
selected designs. This replaces the earlier five-option survey; those options
are withdrawn.

## The design target

Noctivue should look recognizably like Noctivue without making ordinary code
hard to learn or scan. A good direction should:

* make functions, data, branching, and UI descriptions easy to spot;
* avoid punctuation-heavy or keyword-heavy code;
* let a reader predict syntax from a small set of consistent rules;
* retain **minimal**, **compact**, and **expanded** density as equivalent
  ways to write the same program;
* lower to the existing language semantics wherever practical.

The compiler should not infer different behavior from the chosen density.
Minimal code can omit information that is inferable; expanded code can spell
out types, names, and steps. The formatter should move reliably among the
three.

All examples below describe the same function: `twice` accepts an integer and
returns its double. They are conceptual sketches, not valid current Noctivue.
The density examples focus on that function so the visual differences are
easy to compare.

## 1. Name-first equations

```noct
twice n = n * 2
twice(n: Int) -> Int = n * 2
twice(n: Int) -> Int =
    doubled = n * 2
    doubled
```

**Visual idea:** functions read as definitions; no `fn` wrapper or required
block marker. **Why it may work:** very short, easy to read aloud, and
distinctive without new punctuation. **Watch for:** declarations versus
assignments and how multi-argument functions are grouped. **Scope:** medium;
parser, formatter, highlighting, and diagnostics change, while function
semantics need not.

## 2. Explicit word-order declarations

```noct
twice n is n * 2
twice(n: Int) gives Int as n * 2
twice(n: Int) gives Int as
    doubled is n * 2
    return doubled
```

**Visual idea:** a small, stable vocabulary (`is`, `gives`, `as`) states the
roles of a definition. **Why it may work:** its grammar is readable from left
to right and avoids arrow-heavy signatures. **Watch for:** using too many
English-like keywords can make code feel like prose rather than code. **Scope:**
medium; it is primarily a surface grammar and tooling migration.

## 3. Typed signatures, separate equations

```noct
twice n = n * 2
twice : Int -> Int
twice n = n * 2
twice : Int -> Int
twice n =
    doubled = n * 2
    doubled
```

**Visual idea:** the type is a compact, separate contract; the definition
shows only computation. **Why it may work:** types and behavior are easy to
scan independently, and the implementation remains equation-like. **Watch
for:** separate signatures can be inconvenient for tiny functions and
overloads need clear rules. **Scope:** medium-high; parser, name resolution,
diagnostics, and formatter need coordinated treatment.

## 4. Arrow functions as the default

```noct
twice = n => n * 2
twice: Int => Int = n => n * 2
twice: Int => Int = n =>
    doubled = n * 2
    doubled
```

**Visual idea:** one arrow rule marks both the function's input/output type
and the body. **Why it may work:** familiar from many modern languages, concise
without a new control-flow model. **Watch for:** overloading `=>` for types,
function bodies, and match arms; choose a distinct rule or one arrow spelling.
**Scope:** low-medium if arrows are only syntax; type and AST changes are
unnecessary.

## 5. Newline-led blocks

```noct
fn twice(n) = n * 2
fn twice(n: Int) -> Int = n * 2
fn twice(n: Int) -> Int
    doubled = n * 2
    doubled
```

**Visual idea:** the declaration ends at the line break; the indented lines
form the body. **Why it may work:** minimal syntax stays short and expanded
code has visible structure without a colon-first marker. **Watch for:** clear
continuation rules for wrapped expressions and reliable editor indentation.
**Scope:** medium; the lexer/parser and formatting rules change, but semantics
can remain.

## 6. Explicit result word

```noct
fn twice(n) result n * 2
fn twice(n: Int) -> Int result n * 2
fn twice(n: Int) -> Int
    doubled = n * 2
    result doubled
```

**Visual idea:** `result` makes the value-producing part unmistakable, while
the rest of the declaration remains familiar. **Why it may work:** helps
newcomers see what a function returns and keeps the block boundary visually
light. **Watch for:** noisy repetition and confusion with early-return
statements. Treat it as a final-expression introducer, not a new return
mechanism. **Scope:** medium; a surface change plus careful return diagnostics.

## 7. Data-first declarations

```noct
twice n = n * 2
twice(n: Int) -> Int = n * 2
twice
    input n: Int
    output Int
    body
        doubled = n * 2
        doubled
```

**Visual idea:** the function's name owns an explicit input/output contract
and body, making the API visible before its implementation. **Why it may
work:** useful for APIs and teaching typed code; the body stays ordinary
Noctivue code. **Watch for:** extra vertical space and rules for omitting
unused clauses in compact code. **Scope:** high-medium because grouped
declarations affect parser, formatter, navigation, and incremental edits.

## 8. Minimal keyword, explicit block word

```noct
twice n = n * 2
make twice(n: Int) -> Int = n * 2
make twice(n: Int) -> Int do
    doubled = n * 2
    doubled
done
```

**Visual idea:** ordinary functions use a compact equation; `make ... do ...
done` is reserved for bodies that benefit from explicit block boundaries.
**Why it may work:** small code stays small, while long code can be made
unambiguous. **Watch for:** two body forms must have identical meaning and
formatter behavior; avoid requiring `do/done` for normal functions. **Scope:**
medium; primarily grammar and tooling.

## 9. Indented declaration clauses

```noct
twice n = n * 2
twice takes n: Int, gives Int = n * 2
twice
    takes n: Int
    gives Int
    body
        doubled = n * 2
        doubled
```

**Visual idea:** longer signatures grow into aligned, named clauses instead
of accumulating punctuation on one line. **Why it may work:** the short form
is compact and the expanded form makes each role explicit. **Watch for:** the
expanded form should not repeat facts merely to look structured. Consider
allowing only clauses the declaration actually needs. **Scope:** medium-high;
the grammar, formatter, editor support, and diagnostics must agree on clause
attachment.

## 10. Function values with readable contracts

```noct
twice = n => n * 2
twice: Int to Int = n => n * 2
twice: Int to Int = n =>
    doubled = n * 2
    doubled
```

**Visual idea:** a function is a value, and `to` reads the input-to-output
contract. **Why it may work:** one consistent model for named functions,
callbacks, and UI event handlers; no separate block grammar is needed.
**Watch for:** parentheses and precedence when functions are passed or
returned, and the difference between multiple inputs and one tuple input.
**Scope:** medium if it lowers to existing function types; higher if closure
semantics are also changed.

## At-a-glance comparison

| Direction | Main visual signature | Readability strength | Main risk | Relative surface/tooling work |
| --- | --- | --- | --- | --- |
| Name-first equations | `twice n = ...` | Direct, compact definitions | Assignment/declaration ambiguity | Medium |
| Word-order declarations | `gives ... as ...` | Reads left to right | Too much keyword prose | Medium |
| Separate type equations | Signature line + definition | Contract and body are distinct | Two-line ceremony | Medium-high |
| Arrow functions | `n => ...` | Familiar and concise | Arrow overloading | Low-medium |
| Newline-led blocks | Indented body, no marker | Clean expanded code | Continuation ambiguity | Medium |
| Explicit result word | `result ...` | Return value is obvious | Repetition | Medium |
| Data-first declarations | Inputs/outputs above body | API contracts stand out | More vertical ceremony | Medium-high |
| Optional explicit blocks | `do ... done` when useful | Simple and explicit | Two block forms | Medium |
| Indented clauses | One property per line | Long signatures scan well | Over-structured declarations | Medium-high |
| Function values | `Int to Int` | Consistent with callbacks | Arity and precedence rules | Medium |

These are ten candidate directions, not ten required features. Several are
compatible at the level of visual principles (for example, name-first
equations with newline-led blocks). A final language should choose one
coherent grammar rather than combine every option.

## Possible Noctivue vocabulary

Unique identity should come from consistent grammar, not from replacing every
familiar word. These are optional candidates; none is adopted. The compiler
must assign each a concrete, checkable meaning:

| Word | Possible meaning | Why it could be useful |
| --- | --- | --- |
| `shape` | Product type with named, typed fields | A clear counterpart to record/struct declarations |
| `choice` | Closed tagged union | Signals that all alternatives are known |
| `route` | Exhaustive, value-producing branch over a `choice` or result type | Enables compile-time missing-case errors |
| `mend` | Explicit typed recovery from selected failure cases | Avoids broad catches and hidden fallback behavior |
| `noct` | Explicit executable entry declaration | Removes special treatment of a function merely named `main` |

These words are not globally unique claims. Before adoption, check collisions
with current identifiers and packages; reserving them may break source code.
Do not introduce `weave`, `seal`, or similar branding words unless their
semantics justify the vocabulary and the chosen grammar actually needs them.

## Cost and safe evaluation

If a direction only changes surface syntax and lowers to the current AST/HIR,
it should not require rewriting the runtime or backends. All ten still need
parser and formatter work, syntax highlighting, language-server behavior,
diagnostics, documentation, examples, standard-library sources, tests, and a
source migration plan. The options involving grouped multiline declarations
or new function-value rules are more likely to need deeper compiler changes.

Before selecting any direction:

1. Prototype it on the same small corpus: functions, records, choices,
   branching, errors, loops, modules, and a representative UI component.
2. Have new and experienced programmers read and edit it without a tutorial,
   and compare errors and completion behavior—not just attractive examples.
3. Confirm minimal, compact, and expanded forms parse to equivalent ASTs and
   behave identically.
4. Test formatting both ways and assess real file readability at ordinary
   project scale.

No option is selected here. The next decision should follow those comparisons,
not novelty alone.
