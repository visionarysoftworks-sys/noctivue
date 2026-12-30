---
title: Redesign implementation gaps
description: What remains outside the approved Noctivue redesign implementation.
sidebar_position: 4
---

# Redesign implementation gaps

This page separates the approved redesign from implementation work that is not
yet complete.

## Removed legacy surface

The redesigned baseline removes these forms:

| Removed | Replacement |
|---|---|
| `fn` | `derive` or `shift` |
| `struct` | `archetype` |
| `enum` | `state` |
| `match` | `route` |
| `trait` | `contract` |
| `impl` | `extend` |
| `export` | public by default; `private` for hiding |
| lone `=` bindings/updates | `:` and `<-` |
| compound assignment | colon updates |
| angle-bracket generics | square-bracket generics |
| unqualified variants | variants qualified by their owning `state` |

## Systems and runtime gaps

The approved specification still requires complete implementation and
validation for:

- effect enforcement for `derive` and `shift`;
- route exhaustiveness and unreachable-row diagnostics;
- ownership moves and borrow lifetime enforcement;
- explicit async/concurrency scopes;
- first-class C ABI declarations and safe wrappers;
- runtime lowering and rendering for the typed UI `surface`/`bind` DSL (E0210);
- converter coverage for the full `.nv` inventory;
- repository-wide migration of existing sources.

The UI DSL's parser, type-checker, formatter, language-server, and editor
support exist. Its approved declaration and component contract is documented
in [UI DSL](/docs/language/ui-dsl); execution remains unavailable until
provider lowering and runtime projection are implemented.

## Runtime limits outside the redesign

Existing runtime capabilities have implementation limits even where the source
surface is valid. In particular:

- list/string slicing and some collection methods may remain runtime-limited;
- native and interpreter FFI behavior may differ until native support is
  complete;
- VM support may lag interpreter support for newer backend constructs.

## Reporting mismatches

If a redesigned example parses but executes differently, include the exact
source, command, and output in an issue. Syntax examples must follow the
approved baseline even where runtime support is still being completed.
