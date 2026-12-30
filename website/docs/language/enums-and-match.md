---
title: States and routes
description: Model closed choices with states and handle them with exhaustive routes.
sidebar_position: 9
---

# States and routes

`state` declares a closed set of alternatives. Variants belong to their state
type and may carry named payloads:

```nv
state Shape:
    Circle(radius: Float)
    Square(side: Float)
    Unknown
```

Construct a variant by qualifying its name and naming each payload:

```nv
state Shape:
    Circle(radius: Float)
    Square(side: Float)
    Unknown

derive area(shape: Shape) -> Float:
    route shape:
        Shape.Circle(radius: r): 3.14159 * r * r
        Shape.Square(side: s): s * s
        Shape.Unknown: 0.0

shift main():
    let shape: Shape.Circle(radius: 2.0)
    println("{area(shape)}")
```

Every `route` row starts with a pattern and produces a value. A route is
ordered and first-match: put specific cases before general ones. The compiler
checks exhaustiveness; use a final `otherwise` row when the cases do not prove
coverage.

## Guards

Rows can include a `if` guard. The fallback handles values not covered by the
guard:

```nv
derive classify(n: Int) -> String:
    route n:
        0: "zero"
        value if value < 0: "negative"
        otherwise: "positive"
```

## Routes produce values

A route can be used as an expression, including in a binding:

```nv
state Status:
    Ready
    Failed(message: String)

derive label(status: Status) -> String:
    let result: route status:
        Status.Ready: "ready"
        Status.Failed(message: text): "failed: {text}"
    result
```

Rows may contain indented blocks when a result needs multiple steps; the
block's final expression is the row's value. `Option` and `Result` use the
same qualified-variant syntax:

```nv
Option[String]                 // Option.Some(value: text), Option.None
Result[Int, String]            // Result.Ok(value: number), Result.Err(error: text)
```

See [Options and results](/docs/language/options-and-results) for propagation
and recovery.

## Next

Handle absence and failure explicitly with
[`Option` and `Result`](/docs/language/options-and-results).
