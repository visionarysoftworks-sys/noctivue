# Noctivue: Fifteen Language Style Directions

Status: design exploration. This replaces the previous ten-option survey.
Nothing here is selected, and every code sample is conceptual rather than
valid current Noctivue.

## The requested mix

The first four preserve the visual families you singled out, in this order:

1. Equations and named cases.
2. Semantic labels at the left edge.
3. Named value flows.
4. Prefix forms.

Options 5–10 deliberately combine those four families. Options 11–15 explore
five different language models and visual identities. The code is longer
than the previous survey so each proposal can be judged across data,
computation, branching, and program structure.

All options retain Noctivue's defining density ladder:

* **Minimal:** omit inferable detail.
* **Compact:** keep a small definition on one line.
* **Expanded:** spell out names, types, decisions, and steps.

The three forms must lower to equivalent ASTs and behavior. Density changes
how much structure is written, not what a program does.

Most examples use one common task: represent a point, calculate its distance
from the origin, classify it by horizontal position, and print the results.
The five fresh directions use examples that better expose their different
models.

## Four favored visual families

### 1. Equations and named cases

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

**Density, same function:**

```noct
twice n = n * 2
twice(n: Int) -> Int = n * 2
twice(n: Int) -> Int =
  doubled = n * 2
  doubled
```

**Identity:** programs read as definitions and equations; patterns are
ordinary ways to define cases. **Strength:** extremely compact and readable
for transformations. **Cost/risk:** distinguish definitions from assignments
and establish predictable rules for overloaded names and pattern coverage.
Mostly a parser/tooling migration; the runtime model can stay unchanged.

### 2. Semantic labels at the left edge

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
      when 0        => Origin
      when positive => East(p.x)
      otherwise     => West(-p.x)

program main
  body
    p = Point(x: 3, y: 4)
    print(manhattan(p))
    print(zone(p))
```

**Density, same function:**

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

**Identity:** line-leading role words make the file outline visible at a
glance. **Strength:** approachable for beginners and navigable in large files.
**Cost/risk:** labels can become repetitive; compact syntax should omit
obvious roles. Medium-high formatter, parser, and editor work.

### 3. Named value flows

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

**Density, same function:**

```noct
flow twice(n) = n |> double
flow twice(n: Int) -> Int = n |> double
flow twice(n: Int) -> Int
  doubled = n |> double
  doubled
```

**Identity:** named intermediate values turn transformations into visible
steps. **Strength:** useful for data processing and UI event paths. **Cost/risk:**
specify extra stage inputs, branching, errors, and effects; do not turn ordinary
control flow into a graph language unless that is intended. Medium-high for
syntax sugar, high for new flow semantics.

### 4. Prefix forms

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

**Density, same function:**

```noct
(fn twice (n) (* n 2))
(fn twice ((n Int)) Int (* n 2))
(fn twice ((n Int)) Int
  (let doubled (* n 2))
  doubled)
```

**Identity:** every form puts its operation first; nesting is structural,
not indentation-dependent. **Strength:** consistent for tooling,
transformations, and macros. **Cost/risk:** parenthesis density creates the
steepest reading cost in this group. High source and tooling migration;
semantics need not change.

## Six combinations of the favored families

### 5. Equation core with left-edge type roles

```noct
type Point
  field x: Int
  field y: Int

type Zone
  case Origin
  case East(Int)
  case West(Int)

manhattan p = abs(p.x) + abs(p.y)

zone p
  | p.x == 0 = Origin
  | p.x > 0  = East(p.x)
  | otherwise = West(-p.x)

program main =
  let p = Point(3, 4)
  print(manhattan(p))
  print(zone(p))
```

**Density, same function:**

```noct
twice n = n * 2
function twice(input n: Int) output Int = n * 2
function twice
  input n: Int
  output Int
  body
    doubled = n * 2
    doubled
```

**Blend:** equation-first computation, explicit left-edge labels for data
contracts. **Why combine them:** compact algorithms, but visible public
structure. **Risk/cost:** two declaration idioms need clear boundaries;
medium-high tooling work.

### 6. Colon-led definitions whose bodies can become flows

```noct
shape Point { x: Int, y: Int }
choice Zone: Origin | East(Int) | West(Int)

manhattan p:
  x: p.x |> abs
  y: p.y |> abs
  x + y

zone p:
  p.x |> classify_x(p)
  where:
    classify_x x p:
      | x == 0: Origin
      | x > 0: East(x)
      | otherwise: West(-x)

main:
  p: Point(3, 4)
  p |> manhattan |> print
  p |> zone |> print
```

**Density, same function:**

```noct
twice n: n * 2
twice(n: Int) -> Int: n |> double
twice(n: Int) -> Int:
  doubled: n |> double
  doubled
```

**Blend:** colon-led definitions remain the declaration grammar; a pipeline
is available inside a definition when it helps. **Why combine them:** no forced flow
ceremony for simple arithmetic, but long transformations stay explicit.
**Risk/cost:** pipeline precedence and argument insertion must be predictable;
low-to-medium compiler changes.

### 7. Prefix declarations with readable flow stages

```noct
(module geometry
  (shape Point (x Int) (y Int))
  (choice Zone Origin (East Int) (West Int))

  (flow manhattan ((p Point)) Int
    (let x (pipe (. p x) abs))
    (let y (pipe (. p y) abs))
    (+ x y))

  (flow zone ((p Point)) Zone
    (choose (. p x)
      (case 0 Origin)
      (case positive (East (. p x)))
      (case negative (West (neg (. p x))))))

  (flow main () Unit
    (let p (Point 3 4))
    (pipe p manhattan print)
    (pipe p zone print)))
```

**Density, same function:**

```noct
(flow twice (n) (* n 2))
(flow twice ((n Int)) Int (pipe n double))
(flow twice ((n Int)) Int
  (let doubled (pipe n double))
  doubled)
```

**Blend:** uniform prefix structure with explicit named value stages.
**Why combine them:** readers get predictable parse shape without giving up
traceable transformations. **Risk/cost:** the visual uniformity does not
remove nested parentheses; high source/tooling migration.

### 8. Prefix-shaped declarations with left-edge roles

```noct
(program geometry
  (type Point
    (field x Int)
    (field y Int))

  (type Zone
    (case Origin)
    (case East Int)
    (case West Int))

  (function manhattan
    (input p Point)
    (output Int)
    (body (+ (abs (. p x)) (abs (. p y)))))

  (function zone
    (input p Point)
    (output Zone)
    (body
      (choose (. p x)
        (when 0 Origin)
        (when positive (East (. p x)))
        (otherwise (West (neg (. p x)))))))

  (program main
    (body
      (let p (Point 3 4))
      (print (manhattan p))
      (print (zone p)))))
```

**Density, same function:**

```noct
(function twice (input n) (* n 2))
(function twice (input (n Int)) (output Int) (* n 2))
(function twice
  (input (n Int))
  (output Int)
  (body
    (let doubled (* n 2))
    doubled))
```

**Blend:** prefix syntax makes boundaries explicit; role words keep
declarations readable. **Why combine them:** stronger navigation cues than
plain S-expressions. **Risk/cost:** very explicit but potentially ceremonial;
high formatter and editor effort.

### 9. Value flows with case rows at branch points

```noct
shape Point { x: Int, y: Int }
choice Zone: Origin | East(Int) | West(Int)

flow manhattan(p: Point) -> Int:
  abs_x: p.x |> abs
  abs_y: p.y |> abs
  abs_x + abs_y

flow zone(p: Point) -> Zone:
  route p.x:
    0: Origin
    positive: East(p.x)
    negative: West(-p.x)

flow main() -> Unit:
  p: Point(3, 4)
  p |> manhattan |> print
  p |> zone |> print
```

**Density, same function:**

```noct
flow twice(n): n |> double
flow twice(n: Int) -> Int: n |> double
flow twice(n: Int) -> Int:
  route n:
    value: value |> double
```

**Blend:** data moves through named stages; only a branching stage expands
into aligned cases. **Why combine them:** the pipeline stays linear until
the program actually branches. **Risk/cost:** scope of `route` and range
exhaustiveness need specification; medium-high parser and diagnostics work.

### 10. Equations with prefix-form local structure

```noct
Point = (shape (x Int) (y Int))
Zone = (choice Origin (East Int) (West Int))

manhattan p =
  (+ (abs (. p x))
     (abs (. p y)))

zone p =
  (route (. p x)
    (case 0 Origin)
    (case positive (East (. p x)))
    (otherwise (West (neg (. p x)))))

main =
  (let p (Point 3 4))
  (print (manhattan p))
  (print (zone p))
```

**Density, same function:**

```noct
twice n = (* n 2)
twice (n Int) = (* n 2)
twice (n Int) =
  (let doubled (* n 2))
  doubled
```

**Blend:** top-level equations remain friendly; parentheses are used only for
nested expressions and cases. **Why combine them:** a gentler route toward
structural syntax than requiring every construct to be prefix-shaped.
**Risk/cost:** mixed prefix/infix boundaries need strict formatter rules;
medium-high parser and editor work.

## Five fresh visual families

These five do not simply recombine the four favored grammars. They explore
different organizing ideas. “Fresh” means new in this survey, not a claim
that no other language has used a related idea.

### 11. Relational rules

```noct
record Point(x: Int, y: Int)
variant Zone = Origin | East(Int) | West(Int)

rule manhattan(Point(x, y)) yields distance:
  distance = abs(x) + abs(y)

rule zone(Point(0, _)) yields Origin
rule zone(Point(x, _)) yields East(x) when x > 0
rule zone(Point(x, _)) yields West(-x) when x < 0

start:
  p = Point(3, 4)
  ask manhattan(p)
  ask zone(p)
```

**Density, same relation:**

```noct
rule twice(n) yields n * 2
rule twice(n: Int) yields Int as n * 2
rule twice(n: Int) yields Int:
  doubled = n * 2
  conclude doubled
```

**Identity:** computation is a set of facts and rules that establish results.
**Strength:** excellent fit for validation, constraints, and exhaustive
patterns. **Cost/risk:** recursive rules, ambiguity, and evaluation order
would need strict limits to keep behavior understandable. High if rules
change execution semantics.

### 12. Event-first state transitions

```noct
model Geometry
  point: Point = Point(3, 4)
  zone: Zone = Origin
  distance: Int = 0

on Start
  distance := manhattan(point)
  zone := classify(point)

on Move(dx: Int, dy: Int)
  point := Point(point.x + dx, point.y + dy)
  distance := manhattan(point)
  zone := classify(point)

show Geometry
  text(distance)
  text(zone)
```

**Density, same transition:**

```noct
on Double(n) => n * 2
on Double(n: Int) gives Int => n * 2
on Double(n: Int) gives Int
  doubled = n * 2
  publish doubled
```

**Identity:** programs are organized around events, state updates, and
observable output rather than a conventional `main` call tree. **Strength:**
natural for UI, interactive applications, and event-driven code. **Cost/risk:**
state ownership, ordering, cancellation, and side effects become language
semantics. High compiler/runtime impact; best treated as an optional
application layer unless adopted pervasively.

### 13. Query and comprehension language

```noct
record Point(x: Int, y: Int)

fn manhattan(p: Point) -> Int =
  abs(p.x) + abs(p.y)

fn classify(p: Point) -> Text =
  select
    when p.x == 0 then "origin"
    when p.x > 0 then "east"
    else "west"

fn report(points: List<Point>) -> List<Text> =
  from p in points
  where manhattan(p) > 0
  select classify(p)

fn main() -> Unit =
  points = [Point(3, 4), Point(0, 0)]
  for line in report(points)
    print(line)
```

**Density, same transformation:**

```noct
from n in values select n * 2
from n: Int in values select n * 2
from n: Int in values
  let doubled = n * 2
  select doubled
```

**Identity:** `from / where / select` gives collection transformations a
consistent, readable grammar. **Strength:** data filtering and mapping read
like small queries without nested callback syntax. **Cost/risk:** define
evaluation order, laziness, and whether this syntax applies only to
collections or to any effect. Medium-high parser/type-checker work; runtime
changes depend on the chosen semantics.

### 14. Type-centered methods

```noct
record Point(x: Int, y: Int)
variant Zone = Origin | East(Int) | West(Int)

Point:
  distance_from_origin(self) -> Int
    abs(self.x) + abs(self.y)

  zone(self) -> Zone
    if self.x == 0 then Origin
    else if self.x > 0 then East(self.x)
    else West(-self.x)

program main() -> Unit
  point = Point(3, 4)
  print(point.distance_from_origin())
  print(point.zone())
```

**Density, same method:**

```noct
Int:
  twice(self) = self * 2

Int:
  twice(self: Int) -> Int = self * 2

Int:
  twice(self: Int) -> Int
    doubled = self * 2
    doubled
```

**Identity:** behavior lives beside the data it operates on; calls read as
messages to values. **Strength:** simple mental mapping for domain models and
UI widgets. **Cost/risk:** define extension methods, orphan rules, traits,
visibility, and method conflicts without imposing an object hierarchy.
Medium-high compiler/name-resolution work.

### 15. Resource and lifetime scopes

```noct
record Point(x: Int, y: Int)

fn render_report(point: Point) -> Unit
  with canvas = open_canvas()
  with label = create_label()

  canvas.draw_text(label, manhattan(point))
  canvas.present()

  release label
  release canvas

fn main() -> Unit
  point = Point(3, 4)
  render_report(point)
```

**Density, same scoped operation:**

```noct
with file = open(path) => read(file)
with file: File = open(path) => read(file)
with file: File = open(path)
  contents = read(file)
  release file
  contents
```

**Identity:** resource acquisition, use, and release are visible in the
shape of a scope rather than hidden in generic cleanup logic. **Strength:**
clear ownership and lifecycle code, especially for native UI and system APIs.
**Cost/risk:** cleanup on errors, early returns, async suspension, and
ownership transfer must be defined precisely. Potentially high type-checker
and runtime work; a scoped syntax feature could lower to existing ownership
semantics.

## Comparison

| # | Direction | Family | Main identity | Main risk |
| --- | --- | --- | --- | --- |
| 1 | Equations and named cases | Favored | Definitions are equations | Assignment ambiguity |
| 2 | Semantic labels at the left edge | Favored | Roles appear at line starts | Repetitive labels |
| 3 | Named value flows | Favored | Intermediate values are visible | Branch/effect rules |
| 4 | Prefix forms | Favored | One structural grammar | Parenthesis density |
| 5 | Equations + left-edge roles | Combination | Compact logic, explicit declarations | Two idioms |
| 6 | Colon definitions + optional flows | Combination | Simple definitions, staged complex work | Pipeline precedence |
| 7 | Prefix + named flows | Combination | Structured, traceable transformations | Verbose nesting |
| 8 | Prefix + left-edge roles | Combination | Explicit tree with semantic labels | Visual ceremony |
| 9 | Flows + case rows | Combination | Branches are visible inside a flow | Exhaustiveness |
| 10 | Equations + local prefix forms | Combination | Friendly top level, structured nesting | Mixed boundaries |
| 11 | Relational rules | Fresh | Results established by rules | Evaluation model |
| 12 | Event-first transitions | Fresh | Events update observable state | Runtime semantics |
| 13 | Queries and comprehensions | Fresh | Collections read as queries | Laziness/effects |
| 14 | Type-centered methods | Fresh | Behavior sits beside data | Method resolution |
| 15 | Resource/lifetime scopes | Fresh | Ownership and cleanup are visible | Error/async cleanup |

The five fresh directions may require semantic changes, not just a new parser.
Those costs should be evaluated separately from visual appeal. All options
still need examples for errors, loops, modules, generics, async work, and UI
components before any style is selected.

## Candidate Noctivue vocabulary

These remain optional, compiler-checkable concepts rather than branding
synonyms:

| Word | Potential meaning |
| --- | --- |
| `shape` | Product type with named, typed fields |
| `choice` | Closed tagged union |
| `route` | Exhaustive, value-producing branch |
| `mend` | Explicit typed recovery from selected failures |
| `noct` | Explicit executable entry declaration |

They are not claims of global uniqueness. Reserving any spelling can break
existing identifiers; check package collisions and provide migration
diagnostics before adoption.

## Focused synthesis: colon definitions, flows, and route rules

Options 6, 9, and 11 can combine without making all Noctivue code a pipeline
or turning the compiler into a general logic engine. Use option 6's
colon-led definitions as the default, option 9's case rows at real branch
points, and option 11's rule-like visual form only inside those finite case
tables.

### Core example

```noct
shape Point { x: Int, y: Int }
choice Zone: Origin | East(Int) | West(Int)

manhattan p:
  x: p.x |> abs
  y: p.y |> abs
  x + y

zone p:
  route p.x:
    0: Origin
    x when x > 0: East(x)
    otherwise: West(-p.x)

main:
  p: Point(3, 4)
  p |> manhattan |> print
  p |> zone |> print
```

### Density ladder

The same branch can be written at each density without changing its meaning:

```noct
zone p: route p.x { 0: Origin; x when x > 0: East(x); otherwise: West(-p.x) }
zone(p: Point) -> Zone: route p.x { 0: Origin; x when x > 0: East(x); otherwise: West(-p.x) }
zone(p: Point) -> Zone:
  route p.x:
    0: Origin
    x when x > 0: East(x)
    otherwise: West(-p.x)
```

Minimal omits inferable types. Compact keeps the typed definition and route
rows on one line. Expanded names the input and lays out each decision. A
formatter should be able to move between these forms while preserving the
same route AST.

### Rules that keep the merge learnable

* A function body begins with a colon: `name inputs: expression`. The
  definition separator is a colon, not an equality symbol.
* `|>` is ordinary call sugar: `value |> f(extra)` means `f(value, extra)`.
  It never silently changes argument order or starts parallel work.
* `name: expression` binds a local value. Parameter and field type
  annotations also use colons in their declaration positions.
* `route value:` introduces a finite, expression-valued decision table. Each
  row uses a colon between its pattern/guard and result.
* Route rows run top to bottom; the first matching row wins. Require an
  `otherwise` row unless the compiler can prove full coverage, and diagnose
  unreachable rows where possible.
* Keep `==` for equality comparisons; the colon replaces definition,
  binding, and route-result separators, not comparison operators.
* Route rows are not general logic rules: no backtracking, unbounded search,
  side effects, or recursive rule evaluation. The compiler lowers them to
  existing pattern-match/conditional nodes.

This assigns each visual idea one job: colon-led definitions declare
computations, pipes show optional linear transformations, and routes make
branching visible. The rule-table look from option 11 improves how cases scan
without importing its larger execution model.

### What still needs testing

The main trade-off is having both function-wide pattern clauses and `route`
tables. A prototype should choose one canonical form for function-wide
pattern clauses and reserve `route` for branching inside a function, or remove
one form if they feel redundant. Test negative and overlapping guards,
missing fallback cases, nested routes, errors, and UI event handling. The
surface change should be medium if it lowers to current AST nodes; adopting
relational evaluation semantics would make it a substantially larger language
and runtime project.
