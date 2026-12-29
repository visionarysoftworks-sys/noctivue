# Noctivue: Ten Language Styles With a Stronger Visual Identity

Status: design exploration. These ten directions replace the previous ten;
none is selected. Every code sample is a conceptual sketch, not valid current
Noctivue.

## What this round is testing

The previous survey mostly compared short function spellings. That was not
enough to tell whether a style had a real identity. This round uses fuller
examples so each direction can be judged across data, functions, branching,
and a runnable-looking entry point.

Every option is designed around the same small program:

* `Point` stores two integers;
* `Zone` is `Origin`, `East(distance)`, or `West(distance)`;
* `manhattan` calculates a point's distance from the origin;
* `zone` classifies a point by its horizontal coordinate;
* `main` constructs a point and prints both answers.

The three density forms must still express one program and lower to the same
AST and behavior:

* **Minimal:** omit inferable types and unnecessary structure.
* **Compact:** put small declarations and bodies on one line.
* **Expanded:** make names, types, cases, and steps easy to scan.

The syntax may change; the behavior must not. New vocabulary is useful only
when it names a compiler-checked concept.

## 1. Equations and named cases

```noct
Point = { x: Int, y: Int }
Zone = Origin | East(Int) | West(Int)

manhattan p = abs(p.x) + abs(p.y)

zone p
  | p.x == 0 = Origin
  | p.x > 0  = East(p.x)
  | otherwise = West(-p.x)

main =
  p = Point(3, 4)
  print(manhattan(p))
  print(zone(p))
```

**Identity:** the program reads as a set of definitions and equations. Data
variants and function cases are visible without separate declaration
ceremony. **Density, same function:**

```noct
twice n = n * 2
twice(n: Int) -> Int = n * 2
twice(n: Int) -> Int =
  doubled = n * 2
  doubled
```

**Why it may work:** highly scannable for data transformations; the rule
“name, inputs, equals, result” is easy to learn. **Cost/risk:** distinguish
definitions from assignments, and give overloaded functions and local
bindings clear rules. Medium parser/tooling migration; no runtime change is
expected.

## 2. Guard rows as the main branching form

```noct
shape Point { x: Int, y: Int }
choice Zone = Origin | East(Int) | West(Int)

fn manhattan(p: Point) -> Int =
  abs(p.x) + abs(p.y)

fn zone(p: Point) -> Zone
  when p.x == 0 => Origin
  when p.x > 0  => East(p.x)
  else           => West(-p.x)

fn main() -> Unit =
  let p = Point(3, 4)
  print(manhattan(p))
  print(zone(p))
```

**Identity:** decisions are a vertical list of readable conditions, not a
nested expression or a separate `match` block. **Density, same function:**

```noct
twice n = n * 2
twice(n: Int) -> Int = n * 2
twice(n: Int) -> Int
  let doubled = n * 2
  doubled
```

**Why it may work:** guard rows scale from two cases to many and are easy to
scan top to bottom. **Cost/risk:** specify exhaustiveness, ordering, and
whether guards can have side effects. Medium migration, with type checking
still lowering to existing branch nodes.

## 3. Type contract first, body second

```noct
Point : Type
Point = { x: Int, y: Int }

Zone : Type
Zone = Origin | East(Int) | West(Int)

manhattan : Point -> Int
manhattan p = abs(p.x) + abs(p.y)

zone : Point -> Zone
zone p
  | p.x == 0 = Origin
  | p.x > 0  = East(p.x)
  | otherwise = West(-p.x)

main : Unit
main =
  p = Point(3, 4)
  print(manhattan(p))
  print(zone(p))
```

**Identity:** API contracts form a visible index before the executable
definitions. Types are first-class declarations, not annotations hidden in
parameter lists. **Density, same function:**

```noct
twice n = n * 2
twice : Int -> Int
twice n = n * 2
twice : Int -> Int
twice n =
  doubled = n * 2
  doubled
```

**Why it may work:** easy to review public APIs and learn types separately
from implementation. **Cost/risk:** small functions take more lines, and
signatures must attach unambiguously to definitions. Medium-high parser,
navigation, and diagnostics work; runtime semantics stay unchanged.

## 4. Input/output contracts on every definition

```noct
shape Point has x: Int, y: Int
choice Zone has Origin, East(Int), West(Int)

define manhattan
  takes p: Point
  gives Int
  as abs(p.x) + abs(p.y)

define zone
  takes p: Point
  gives Zone
  as
    if p.x == 0 then Origin
    else if p.x > 0 then East(p.x)
    else West(-p.x)

define main
  gives Unit
  as
    p = Point(x: 3, y: 4)
    print(manhattan(p))
    print(zone(p))
```

**Identity:** declarations use a consistent contract vocabulary: what a
definition takes, gives, and computes. **Density, same function:**

```noct
twice n gives n * 2
twice(n: Int) gives Int as n * 2
define twice takes n: Int gives Int as
  doubled = n * 2
  doubled
```

**Why it may work:** the signature reads like a compact specification, and
the full form is approachable to new programmers. **Cost/risk:** it can become
wordy; keep `takes/gives/as` for places where they clarify structure instead
of requiring them everywhere. Medium surface/tooling work.

## 5. Case tables for variants and decisions

```noct
shape Point { x: Int, y: Int }

choice Zone
  Origin
  East(distance: Int)
  West(distance: Int)

fn manhattan(p: Point) -> Int =
  abs(p.x) + abs(p.y)

route zone(p: Point) -> Zone by p.x
  0       => Origin
  positive => East(p.x)
  negative => West(-p.x)

fn main() -> Unit =
  let p = Point(3, 4)
  print(manhattan(p))
  print(zone(p))
```

**Identity:** alternatives and their outcomes line up as rows; the compiler
checks that the rows cover the input domain. **Density, same function:**

```noct
route twice(n) = n * 2
route twice(n: Int) -> Int = n * 2
route twice(n: Int) -> Int
  row _ => n * 2
```

**Why it may work:** a decision table is especially clear for enums,
protocols, UI events, and state transitions. **Cost/risk:** numeric ranges
such as `positive` need defined syntax and overlap diagnostics; this should
not replace ordinary `if` for every condition. Medium-high parser and
exhaustiveness work, with existing branch semantics reusable.

## 6. Values flow through named stages

```noct
shape Point { x: Int, y: Int }
choice Zone = Origin | East(Int) | West(Int)

flow manhattan(p: Point) -> Int
  x_distance = p.x |> abs
  y_distance = p.y |> abs
  x_distance + y_distance

flow zone(p: Point) -> Zone
  p.x
  |> choose
      0        => Origin
      positive => East(p.x)
      negative => West(-p.x)

flow main() -> Unit
  Point(3, 4)
  |> manhattan
  |> print
  Point(3, 4)
  |> zone
  |> print
```

**Identity:** a function is a small named flow, with each intermediate value
available to inspect. **Density, same function:**

```noct
flow twice(n) = n |> double
flow twice(n: Int) -> Int = n |> double
flow twice(n: Int) -> Int
  doubled = n |> double
  doubled
```

**Why it may work:** transformations and UI event handling are easy to trace.
**Cost/risk:** define how stages accept extra inputs, branch, fail, and perform
effects; do not turn ordinary control flow into a graph language by accident.
Medium-high if just call syntax; high if flow becomes a new execution model.

## 7. Explicitly paired regions

```noct
shape Point begin
  x: Int
  y: Int
end

choice Zone begin
  Origin
  East(Int)
  West(Int)
end

fn manhattan(p: Point) -> Int begin
  abs(p.x) + abs(p.y)
end

fn zone(p: Point) -> Zone begin
  if p.x == 0 begin
    Origin
  end else if p.x > 0 begin
    East(p.x)
  end else begin
    West(-p.x)
  end
end

fn main() -> Unit begin
  let p = Point(3, 4)
  print(manhattan(p))
  print(zone(p))
end
```

**Identity:** every multiline region has a visible opening and closing word;
indentation is presentation, not parsing. **Density, same function:**

```noct
fn twice(n) = n * 2
fn twice(n: Int) -> Int = n * 2
fn twice(n: Int) -> Int begin
  let doubled = n * 2
  doubled
end
```

**Why it may work:** nesting is explicit in diffs and generated code, and
missing closers get direct diagnostics. **Cost/risk:** closing words can
dominate deeply nested code. Medium parser/tooling work; AST and runtime can
remain unchanged.

## 8. Indentation defines every suite

```noct
shape Point
  x: Int
  y: Int

choice Zone
  Origin
  East(Int)
  West(Int)

fn manhattan(p: Point) -> Int
  abs(p.x) + abs(p.y)

fn zone(p: Point) -> Zone
  if p.x == 0
    Origin
  else if p.x > 0
    East(p.x)
  else
    West(-p.x)

fn main() -> Unit
  p = Point(3, 4)
  print(manhattan(p))
  print(zone(p))
```

**Identity:** the file's silhouette explains its structure. No colon,
braces, or explicit block terminators are required. **Density, same
function:**

```noct
fn twice(n) = n * 2
fn twice(n: Int) -> Int = n * 2
fn twice(n: Int) -> Int
  doubled = n * 2
  doubled
```

**Why it may work:** clean expanded code and minimal punctuation. **Cost/risk:**
the lexer and editor must agree on tabs, continuation lines, and pasted code.
Medium migration; current indentation infrastructure may be reusable, but
block-boundary rules need a deliberate redesign.

## 9. Prefix forms with one rule for every construct

```noct
(module geometry
  (shape Point (x Int) (y Int))
  (choice Zone
    Origin
    (East Int)
    (West Int))

  (fn manhattan ((p Point)) Int
    (+ (abs (. p x)) (abs (. p y))))

  (fn zone ((p Point)) Zone
    (if (= (. p x) 0)
      Origin
      (if (> (. p x) 0)
        (East (. p x))
        (West (- 0 (. p x))))))

  (fn main () Unit
    (let p (Point 3 4))
    (print (manhattan p))
    (print (zone p))))
```

**Identity:** every expression has one structural rule: operator or
construct first, inputs after it. **Density, same function:**

```noct
(fn twice (n) (* n 2))
(fn twice ((n Int)) Int (* n 2))
(fn twice ((n Int)) Int
  (let doubled (* n 2))
  doubled)
```

**Why it may work:** highly regular for parsing, macros, and structural
editing. **Cost/risk:** nested parentheses are unfamiliar and long expressions
are harder to scan for many readers. High tooling and source migration work;
semantics need not change. Treat this as a deliberately high-identity
comparison, not the default recommendation.

## 10. Semantic labels at the left edge

```noct
type Point
  field x: Int
  field y: Int

type Zone
  case Origin
  case East(distance: Int)
  case West(distance: Int)

function manhattan
  input p: Point
  output Int
  body
    abs(p.x) + abs(p.y)

function zone
  input p: Point
  output Zone
  body
    choose p.x
      when 0       => Origin
      when positive => East(p.x)
      otherwise     => West(-p.x)

program main
  body
    p = Point(x: 3, y: 4)
    print(manhattan(p))
    print(zone(p))
```

**Identity:** each line begins with its role—`type`, `field`, `case`,
`function`, `input`, `output`, or `body`—so scanning the left margin reveals
the program outline. **Density, same function:**

```noct
function twice(n) = n * 2
function twice(input n: Int) output Int = n * 2
function twice
  input n: Int
  output Int
  body
    doubled = n * 2
    doubled
```

**Why it may work:** declarations are easy to navigate and beginner errors
can point to a named role. **Cost/risk:** too many labels create visual
repetition; allow compact forms to elide obvious roles. Medium-high grammar
and formatter work.

## Comparison and selection discipline

| Direction | Strongest identity | Ease to learn | Biggest trade-off | Relative surface/tooling work |
| --- | --- | --- | --- | --- |
| Equations and named cases | Definitions as equations | High | Assignment ambiguity | Medium |
| Guard rows | Conditions as a vertical decision list | High | Guard ordering/exhaustiveness | Medium |
| Contract first | API index before implementations | Medium-high | Separate declarations add lines | Medium-high |
| Input/output contracts | `takes` / `gives` / `as` | High | Can become wordy | Medium |
| Case tables | Alternatives aligned as rows | Medium | Numeric range semantics | Medium-high |
| Named value flow | Intermediate values form a path | Medium | Branches and effects need rules | Medium-high to high |
| Paired regions | Visible opener and closer | High | Closing-word noise | Medium |
| Indentation-only | Whitespace is the structure | Medium-high | Editor and continuation rules | Medium |
| Prefix forms | One uniform structural grammar | Low-medium | Parenthesis density | High migration |
| Left-edge labels | Role is visible on every line | High | Repetitive keywords | Medium-high |

These are hypotheses, not user-tested scores. The most useful next step is
not to pick the most novel-looking fragment. Prototype the strongest few on
the same small project and compare the entire file, diagnostics, formatting,
and beginner editing effort.

## Density acceptance test

For whichever direction is tested, formatter and parser tests should prove
that minimal, compact, and expanded spellings of the same program produce
equivalent ASTs and behavior. Each style must also be tried on:

* nested branching and exhaustive variant handling;
* errors, loops, modules, generics, and async code;
* a representative UI declaration and event handler;
* real formatter round-trips, error messages, and editor indentation.

If a direction only changes syntax and lowers to the existing AST/HIR, runtime
and backend work should be limited. New control-flow or type semantics must
be estimated separately rather than hidden inside a syntax proposal.

## Optional Noctivue vocabulary

Distinctiveness can come from grammar, not just exclusive keywords. These
remain candidates—not decisions—and each needs compiler-checked semantics:

| Word | Possible meaning |
| --- | --- |
| `shape` | Product type with named, typed fields |
| `choice` | Closed tagged union |
| `route` | Exhaustive value-producing branch |
| `mend` | Explicit typed recovery from selected failure cases |
| `noct` | Explicit executable entry declaration |

These are not claims that the spellings are globally unique. Reserving them
can break identifiers, so collision checks and migration diagnostics would
be required before adoption.
