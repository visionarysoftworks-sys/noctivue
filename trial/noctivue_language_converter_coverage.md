# Noctivue Language Converter: Source Inventory and Coverage Plan

Status: **limited AST-driven converter prototype**. `noct convert --report
<file.nv>` parses explicitly selected files, reports top-level AST item counts
and parser diagnostics, and proposes conservative changes. `noct convert
--apply <file.nv> --output <new-file.nv>` writes a separate reparsed copy and
never overwrites the input.

Automatic conversions currently include non-generic, non-C-layout structs
with nonempty bodies and supported field types; public/private visibility is
preserved. Functions are converted only when the converter proves the body
pure: supported cases include a single result expression or return, pure
conditionals with value-producing branches, exhaustive literal `match`
statements (rewritten as `route`), and blocks with primitive local `let`/`var`
declarations, plain-name assignments to local mutable variables, pure
`for`/`while` loops over proven-pure expressions, and a final pure result.
Loop bodies are limited to local assignments, nested pure control flow, and
pure expression statements; loop-local declarations and effectful calls
remain for manual review. Only supported local statement separators are
rewritten; compound assignments, non-local assignment targets, non-primitive
locals, effectful bodies, and unsupported expressions also remain for manual
review. Function visibility is preserved. Duplicate match literals,
unsupported patterns, missing fallback arms, and non-expression arms also
require manual review. Legacy enums, traits, impls, tasks, aliases, constants,
statics, modules, UI declarations, re-exports, and unresolved bare
declarations are left unchanged with a manual-review reason; `--apply` exits
unsuccessfully if any such item remains.

The output status names the conversion as a supported subset, not a completed
file migration. This is not a migration result.
The prototype does not yet classify every legacy AST item or produce a
repository-wide inventory. Converter tests and package-specific reports
provide only partial coverage evidence; the inventory and complete coverage
report below remain requirements before the old grammar is removed.

## Baseline

Inventory command: `git ls-tree -r --name-only HEAD` filtered to `.nv` paths.
Repository commit: `c11b822` (2026-12-29). The committed tree contains **5,218**
Noctivue source files:

| Top-level area | `.nv` files | Expected migration role |
| --- | ---: | --- |
| `libs/` | 3,641 | Packages, library sources, package tests and examples |
| `stdlib/` | 981 | Standard library, tests and examples |
| `examples/` | 113 | Applications, tutorials, UI samples and conformance probes |
| `incubator/` | 102 | Incubator libraries and tests |
| `flagship/` | 15 | Flagship libraries and tests |
| `tools/` | 273 | Tooling libraries and tests |
| `tests/` | 72 | Repository-level test sources |
| `trial/` | 15 | Drafts and experiments; classify individually before migration |
| `noct-index/` | 4 | Tool package sources/tests |
| `editors/` | 1 | Editor fixture |
| `noct-cli/` | 1 | CLI fixture/source |
| **Total** | **5,218** | |

This count includes test fixtures, examples, experimental code, and package
templates; it is not a count of production-only files. Re-run the inventory at
migration time and include untracked files that are intentionally part of the
release. Generated build output is excluded unless it is checked in as source.

## Construct coverage matrix

Coverage is **not measured repository-wide**. Each construct must be
recognized by the converter and assigned one of these outcomes: converted
automatically, converted with a review warning, blocked for manual rewrite,
or excluded with a documented reason.

| Legacy construct family | Planned conversion rule | Review/blocked conditions |
| --- | --- | --- |
| `fn`, `struct`, `enum`, bare declarations | Rename by AST role to `derive`/`shift`, `archetype`, `state`; preserve signatures and bodies | Effect classification cannot be inferred safely; ambiguous legacy bare declarations |
| `trait`, `impl`, `where`, `type` | Convert to `contract`, `extend`, inline bounds, and `alias` | Overlapping impls, associated types, specialization, dynamic dispatch |
| `match` | Convert arms to ordered `route` rows; qualify variants; label payload patterns | Nonexhaustive cases, guarded exhaustiveness, statement/expression shape changes |
| `let`/`var`, `=`, compound updates | Produce colon-led bindings and updates; expand `+=` only when the lvalue is safe to evaluate once | Assignment target has side effects, unsupported destructuring, ambiguous type annotation |
| Generic `<T>` syntax | Convert type-parameter/type-application AST nodes to square brackets | `<`/`>` parsed as comparisons, malformed or ambiguous legacy type syntax |
| `export` and imports | Remove `export` from public declarations; add `private` only when legacy visibility requires it; preserve module imports | Package-private behavior, name collisions exposed by public-by-default visibility |
| `Option`/`Result` constructors | Qualify variants and add `value:`/`error:` labels | Custom result-like types or positional payloads without a known field mapping |
| Closures and captures | Convert closure AST to backslash form and infer explicit captures | Escaping borrows, mutable aliasing, capture mode not inferable |
| `|>` and operators | Preserve call tree and precedence; re-parenthesize to the new precedence table | Changed parse tree or evaluation order |
| `extern "C"`, link and repr attributes | Convert ABI declarations to `ffi:`; move link-library names, search paths, and allowed flags to package `integration.link`; use `layout: C` | Unsupported C types, exported ABI ambiguity, ownership/lifetime contract missing |
| `static`, pointers, `defer`, unsafe | Convert only when initialization, access boundaries, and cleanup behavior are explicit | Runtime initialization, unsafe scope, panic/cancellation cleanup, ownership transfer |
| UI DSL and macros | Register supported forms with the typed UI syntax provider | Arbitrary macros, unknown form providers, UI transaction/lifecycle assumptions |
| Comments, braces, semicolons, density | Preserve comments/spans; retain equivalent braces; move semicolon piles to lines; preserve configured density | Comment attachment changes, malformed indentation, mixed formatting preference |

No text substitution or “try both parsers” fallback is allowed. Conversion must
operate on a parsed legacy syntax tree and emit a source map plus review
diagnostics. Any ambiguous transform remains in the old file with a precise
manual-action report; it is never silently guessed.

## Required report from the future converter

For each migration run, report:

1. The source inventory commit and number of discovered `.nv` files, grouped by
   top-level area and source role.
2. Counts of parsed, automatically converted, warning-converted,
   manual-rewrite, and excluded files. These counts must sum to the inventory.
3. Per-file diagnostics with legacy source span, proposed new form, and reason
   for review or blocking.
4. Counts by construct family from the matrix above, including constructs not
   encountered.
5. Reparse results for every converted file, formatter idempotence, and any
   public/private API change caused by dropping `export`.
6. Build/test results for dependency-ordered batches and differential behavior
   checks for programs with executable tests.
7. A zero-unconverted-files check before the old parser is removed, with every
   intentional exclusion approved and documented.

## Migration order

1. Re-inventory the committed tree and classify trial drafts, fixtures,
   generated files, and package templates.
2. Convert parser/type-checker fixtures first, retaining old and new golden
   cases until each feature is covered.
3. Convert dependency roots and standard-library packages in dependency order.
4. Convert `libs/`, `flagship/`, `incubator/`, `tools/`, then applications and
   examples; convert UI packages only after their syntax provider is ready.
5. Run formatter/reparse checks and package tests after each batch; review all
   warning and blocked files manually.
6. Remove old grammar support only after all in-scope files parse in the new
   grammar and the report shows no unexplained exclusions.
