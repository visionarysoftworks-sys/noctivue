# Noctivue Language Design: Review Corpus

Status: **proposed, not compiler-valid**. These programs exercise the selected
language design. They are a design review corpus, not migrated `.nv` files.
Names such as `filesystem`, `window`, and UI widgets stand for library APIs.

## 1. Pure geometry, data types, and exhaustive routes

```nv
archetype Point:
    x: Float
    y: Float

state Region:
    Empty
    Disk(center: Point, radius: Float)
    Box(minimum: Point, maximum: Point)

derive squared_distance(a: Point, b: Point) -> Float:
    let dx: a.x - b.x
    let dy: a.y - b.y
    dx * dx + dy * dy

derive describe(region: Region) -> String:
    route region:
        Region.Empty: "empty"
        Region.Disk(center: center, radius: radius):
            "disk at ({center.x}, {center.y}), radius {radius}"
        Region.Box(minimum: low, maximum: high):
            "box from ({low.x}, {low.y}) to ({high.x}, {high.y})"
```

**Review points:** product versus closed-sum declarations, qualified named
payloads, exhaustive routes, and a multiline route result. The `route` has no
`otherwise` because all `Region` alternatives are covered.

## 2. File-processing CLI, modules, and errors

`filesystem` and `cli` are imported modules. Top-level declarations are
importable without an `export` marker; the helper is visible only in its
defining module.

```nv
import cli
import filesystem

state ReadError:
    Missing(path: String)
    InvalidEncoding(path: String)

archetype Config:
    input: String

private derive normalize_path(path: String) -> String:
    path.trim()

shift run(config: Config) -> Result[Int, ReadError]:
    let path: normalize_path(config.input)
    let contents: filesystem.read_text(path)?
    let lines: contents.lines()
    var accepted: 0

    for line in lines:
        if cli.is_valid(line):
            accepted: accepted + 1

    cli.print("accepted {accepted} rows")
    accepted
```

**Review points:** imports, module visibility, immutable and mutable locals,
effects, loops, `Result` propagation, and ordinary free-function calls.

## 3. Native ABI and checked wrappers

The package/build configuration, not this source block, links the platform
library. The single `ffi:` marker implies the C ABI.

```nv
archetype CPoint:
    layout: C
    x: Int32
    y: Int32

archetype Point:
    x: Int32
    y: Int32

state NativeError:
    NullPointer
    ReadFailed(code: Int32)

ffi:
    read_point(pointer: *mut CPoint) -> Int32

shift read_point_safely(pointer: *mut CPoint) -> Result[Point, NativeError]:
    if pointer == null:
        return Result.Err(error: NativeError.NullPointer)

    unsafe:
        let code: read_point(pointer)
        if code != 0:
            return Result.Err(error: NativeError.ReadFailed(code: code))
        Point(x: (*pointer).x, y: (*pointer).y)
```

**Review points:** C-compatible layout, raw-pointer validation, unsafe
boundaries, a foreign call, and a safe wrapper translating the raw ABI into
Noctivue types. The exact pointer field-access syntax and `null` typing must be
checked against the final grammar.

## 4. UI model, derived value, and callback

The UI forms below are provided by a registered typed UI syntax provider.
Their expansion is illustrative; it is not core syntax or general-purpose
macro syntax.

```nv
model Counter:
    value: 0

pulse doubled(counter: Counter) -> Int:
    counter.value * 2

surface CounterView(counter: Counter):
    column:
        label("Value: {counter.value}")
        label("Doubled: {doubled(counter)}")
        button(
            "Add",
            on_tap: \[&mut counter]() =>
                counter.value: counter.value + 1
        )

bind CounterView(Counter):
    window("Counter")
```

**Review points:** UI-owned state, pure dependency tracking, explicit callback
capture, event serialization, atomic model writes, and mounting/disposal. A
failed event transaction rolls back its model writes; external effects are not
rolled back.

## 5. Generic collection transform, closure, and pipeline

```nv
derive map[Input, Output](
    values: List[Input],
    transform: (Input) -> Output
) -> List[Output]:
    var result: List[Output] <- []
    for value in values:
        result: result.append(transform(value))
    result

derive incremented(values: List[Int]) -> List[Int]:
    values |> map(transform: \value => value + 1)
```

**Review points:** square-bracket generics, inline static typing, function
types, list construction, closure parameters, mutation, and the pipeline rule
`numbers |> map(transform: f)` = `map(numbers, transform: f)`.

## 6. `Option`, `Result`, recovery, and invalid propagation

```nv
state LookupError:
    Missing(key: String)

shift lookup(key: String) -> Result[Option[String], LookupError]:
    filesystem.read_optional(key)

shift display(key: String) -> Result[String, LookupError]:
    let found: lookup(key)?
    route found:
        Option.Some(value: text): Result.Ok(value: text)
        Option.None: Result.Ok(value: "not found")

derive fallback_name(value: Option[String]) -> String:
    value ?? "anonymous"
```

**Review points:** qualified labeled variants, explicit absence recovery,
error propagation, and `??` as lazy `Option` fallback only.

## 7. Density equivalence

Each form below denotes the same pure function after type inference.

```nv
derive twice(value): value * 2
```

```nv
derive twice(value: Int) -> Int: value * 2
```

```nv
derive twice(value: Int) -> Int:
    let doubled: value * 2
    doubled
```

**Review points:** density changes presentation, not evaluation order, effects,
ownership, or type-checking result.

## 8. Rejected programs and diagnostics

### Incomplete route

```nv
state Signal:
    Low
    High

derive label(signal: Signal) -> String:
    route signal:
        Signal.High: "high"
```

**Reject:** the route misses `Signal.Low` and has no `otherwise`.

### Effect inside a pure function

```nv
derive read_config(path: String) -> String:
    filesystem.read_text(path)
```

**Reject:** filesystem I/O is effectful; use `shift`.

### Update of an immutable binding

```nv
let count: 0
count: count + 1
```

**Reject:** `let` is immutable; declare `var count: 0`.

### Borrow escapes its owner

```nv
derive make_reader(value: &String) -> (() -> String):
    \[&value]() => value.clone()
```

**Reject:** the returned closure would outlive the borrowed `value`.

### Duplicate contract implementation

```nv
archetype Point:
    x: Int

contract Show:
    show(self: &Self) -> String

extend Point with Show:
    show(self: &Point) -> String: "point"

extend Point with Show:
    show(self: &Point) -> String: "another point"
```

**Reject:** one `extend` per type/contract pair is allowed.

### Assignment-style equals

```nv
let count = 0
```

**Reject:** lone `=` is removed. Use `let count: 0`.

## Review status

All snippets are **proposed** and **not compiler-valid**. Reviewers should mark
each section accepted, revise it, or reject it. Any revision must be reflected
in the normative grammar and semantic rules before implementation approval.
