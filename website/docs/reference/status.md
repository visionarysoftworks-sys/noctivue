---
title: Language status
description: Implementation status for the redesigned Noctivue language.
sidebar_position: 3
---

# Language status

The approved redesign is implemented in the compiler core and supporting
toolchain incrementally. The status below distinguishes the redesigned surface
from implementation-specific gaps.

## Redesign baseline

The following forms are the language baseline:

| Area | Syntax |
|---|---|
| Product data | `archetype Name:` |
| Closed data | `state Name:` with qualified variants |
| Pure/effectful functions | `derive` / `shift` |
| Interfaces | `contract` / `extend` |
| Bindings | `let name: value`, `let name: Type <- value`, `var name: value` |
| Updates | `name: value` |
| Decisions | `route value:` with `otherwise` fallback |
| Generics | `Name[Type]` and `T: Contract` bounds |
| Visibility | public by default, `private` module declaration modifier |
| Imports | `import`, `::` module qualification, `.` field/member access |
| Closures | `\x => ...`, `\(x, y) => ...`, `() => ...` |
| Type initialization | `<-` for typed initializers and defaults |
| Operators | `==`, `!=`, `|>`, `?`, `??`; no lone `=` or compound assignment |

## Working toolchain

Compiler, formatter, language-server, editor, and website checks are run at
their respective phase gates. Legacy `fn`, `struct`, `enum`, `match`, `trait`,
`impl`, and `export` are removed from the redesigned language baseline. The
compatibility parser still accepts some legacy forms; removing them is gated
on the completed converter and repository-wide migration.
The approved UI DSL has parser/type-checker validation and formatter, language
server, and editor support. Unbound `surface` declarations can be type-checked
as library content but have no runtime representation. Runtime lowering for
`bind` is not implemented; bound applications fail closed with E0210 rather
than running as no-ops. See [UI DSL](/docs/language/ui-dsl) for the approved
contract and its current runtime gate.

## Current implementation caveats

- New syntax and semantics may still be outside some runtime/backend paths
  while conversion and repository-wide migration proceed.
- Async/concurrency, full ownership/lifetime checking, dynamic dispatch,
  macros, UI runtime lowering, and richer systems syntax remain later systems
  work or require further implementation.
- Existing runtime behavior is preserved unless the approved redesign
  intentionally changes it.

For the approved design, see the
[syntax cheat sheet](/docs/reference/syntax). For the implementation ledger,
use the repository test and build results in the implementation handoff.
