# Noctivue Language Change: Implementation Plan

Status: implementation in progress, 2026-12-29. The user approved
`trial/noctivue_language_spec.md` as the design baseline and authorized this
implementation. The LanePulse example in `trial/lane_pulse.nv` remains
illustrative, not compiler-valid. This plan governs implementation ordering
and keeps broad `.nv` migration behind the compiler, editor, and website gates.

## Goal and ordering

Implement the approved language design and bring the
compiler, formatter, language server, VS Code extension, and documentation
website into agreement. Only after those are complete and validated should
existing `.nv` applications, libraries, examples, and packages be migrated.

Required sequence:

1. Specify the complete language in `trial/noctivue_language_spec.md` and
   validate it against representative programs. **Complete:** the user
   approved this baseline; material implementation ambiguities still require
   clarification before proceeding past them.
2. Obtain explicit approval of the grammar and semantic contract.
   **Complete:** approved on 2026-12-29.
3. Implement and test the language/compiler core.
4. Update formatting and language-server behavior.
5. Update VS Code support and the documentation website.
6. Migrate existing `.nv` sources in controlled batches.

The new syntax work is a prerequisite to the requested source migration; it
does not replace the separate systems-language/runtime requirements in
`trial/findings1.md` and `trial/RUNTIME_NATIVE_IN_NOCTIVUE.md`.
The UI DSL v1 contract in `trial/noctivue_ui_dsl_spec.md` is approved. Complete
its compiler/provider, formatter/LSP, editor, website, and runnable-example
gates before rewriting or migrating GUI libraries around it.

## Specification work before implementation

`trial/noctivue_language_spec.md` records the selected design, proposed
normative grammar, and semantic rules. Its review corpus and the pre-migration
inventory are in `trial/noctivue_language_example_corpus.md` and
`trial/noctivue_language_converter_coverage.md`. Before compiler
implementation, finish the keyword-collision audit, reconcile any grammar or
example inconsistencies, and obtain explicit approval of the complete design.
Update the website reference only after that approval.

* **Grammar and colon roles:** specify all declaration, type, body, binding,
  update, call, and route contexts. Use the selected `<-` separator for typed
  local/top-level initializers and parameter defaults; define its precedence
  and newline behavior.
* **Declarations and effects:** follow the selected vocabulary
  (`archetype`/`state`, `derive`/`shift`, `contract`/`extend`), define
  purity/effect checks, and identify which current declaration words survive,
  change, or are removed.
* **Routes and pipelines:** use exhaustive, value-producing, first-match
  routes with `otherwise` fallback; define route diagnostics and nested
  blocks. Pipelines are lowest-precedence, left-associative call sugar with
  first-argument insertion. Neither feature may introduce hidden search,
  concurrency, or error handling.
* **Errors and state:** define `Option`/`Result`, `?`, explicit recovery,
  early return, local mutability, state ownership, reactivity boundaries, and
  callback capture/lifetime behavior.
* **Modules and visibility:** keep explicit imports and `::` module paths;
  make top-level declarations public to importers by default, with `private`
  for module-internal declarations. Remove per-item `export`.
* **Whole-language coverage:** formalize modules, generics/contracts, closures,
  async/concurrency, memory/ownership/FFI, density, formatting, diagnostics,
  and the boundary between core syntax and the approved UI DSL forms in
  `trial/noctivue_ui_dsl_spec.md`.
* **Compatibility:** use a converter/report, migrate all `.nv` sources only
  after the redesigned core and supporting tools are ready, then remove the
  old grammar. No legacy parser mode is planned.

The remaining specification maintenance is to audit contextual parsing and
existing reserved-word spellings against identifiers, packages, generated
highlighting, and diagnostics. The user confirmed that `derive` remains
globally reserved; reconcile the vocabulary with `compiler/src/lexer/meta.rs`
and current website docs rather than adding duplicate entries. The existing FFI linkage touchpoint is the
package manifest's `integration.link` (`nestpkg/src/lib.rs`), consumed by
`noct-cli/src/package_shims.rs`; reuse its structured library, search-path,
and flag fields rather than inventing source-level link annotations.

## Expected implementation touchpoints

These are the primary files identified in the current repository; add further
files only when implementation requires them.

| Area | Expected files | Responsibility |
| --- | --- | --- |
| Lexing and vocabulary | `compiler/src/lexer/token.rs`, `meta.rs`, `mod.rs`, `indent.rs`, `tests.rs` | New tokens/keywords, colon/newline/indent boundaries, operator priority, collision tests |
| Syntax tree and parser | `compiler/src/ast/mod.rs`, `compiler/src/parser/grammar.rs`, `mod.rs`, `tests.rs` | New declarations/expressions, route rows, binding/update forms, parse recovery and spans |
| Name resolution and types | `compiler/src/resolver/classify.rs`, `derive.rs`, `mod.rs`, `compiler/src/typeck/mod.rs`, `tests.rs`, `compiler/src/hir/items.rs`, `types.rs` | Name lookup, route exhaustiveness, pipeline call typing, purity/effect rules, `Result` propagation |
| Diagnostics | `compiler/src/diagnostics/mod.rs`, `render.rs` | Precise errors for malformed colons, invalid guards/effects, missing/unreachable cases, invalid propagation |
| Lowering and execution | `compiler/src/nir/instr.rs`, `lowering.rs`, `verify.rs`; `interp/src/lib.rs`; `compiler/src/backends/cranelift/lower.rs`, `driver.rs`, `llvm.rs`, `wasm.rs` | Prefer lowering pipelines/routes/propagation into existing calls, branches, and Result operations; change NIR/backends only for semantics that cannot desugar |
| Analysis, formatting, CLI, and package linkage | `compiler/src/analysis.rs`, `noct-fmt/src/lib.rs`, `noct-cli/src/cmd_fmt.rs`, `noct-cli/src/package_shims.rs`, `noct-cli/tests/fmt_v2.rs`, `nestpkg/src/lib.rs` | Formatter round trips, syntax-aware analysis, public formatting, and reuse/extension of declarative package link metadata if required |
| Language server | `noctivue-lsp/src/handlers/completion.rs`, `editing.rs`, `tokens.rs`, `signatures.rs`, `worker.rs`, `convert.rs`, plus `noctivue-lsp/tests/` | Completion, semantic tokens, diagnostics, signature help, on-type indentation, and formatting |
| VS Code | `compiler/src/tools/gen_syntax_highlighting.rs`, `editors/vscode/syntaxes/noctivue.tmLanguage.json`, `editors/vscode/language-configuration.json`, `editors/vscode/snippets/noctivue.code-snippets`, `editors/vscode/package.json`, `editors/vscode/src/test/suite/extension.test.ts` | Generated highlighting, colon/indent behavior, snippets, keyword treatment, and extension regression tests |
| Website | `website/docs/reference/syntax.md`, `website/docs/language/writing-styles.md`, `values-and-variables.md`, `functions.md`, `control-flow.md`, `enums-and-match.md`, `options-and-results.md`, `operators.md`, `structs.md`, `modules.md`, relevant start/guides pages, `website/scripts/check-examples.cjs`, and `website/sidebars.ts` if pages move | Normative syntax, examples, tutorials, density guidance, executable-example discovery, and navigation |

The syntax highlighter JSON is generated from compiler token metadata; update
the generator/input table and regenerate the JSON rather than hand-maintaining
two keyword inventories.

## Phases and gates

### Phase 0 — Freeze the language contract

Complete the final consistency review of the proposed grammar and semantics.
Use LanePulse plus the companion systems, CLI, generic-library, and UI corpus
covering declarations, nested routes, closures, errors, loops, modules,
generics, memory/FFI, and reactive surfaces. Keep the corpus conceptual until
the design is approved; do not treat it as compiler-valid evidence.

**Gate:** reviewers can determine the AST and behavior of each example without
guessing; proposed keyword collisions are understood; the user explicitly
approves the complete specification. No implementation or production source
migration begins before approval.

### Phase 1 — Compiler core

Implement lexer/parser/AST support, then resolution, typing, diagnostics, and
lowering. Keep the implementation desugaring-first:

* `|>` lowers to ordinary calls with documented argument insertion.
* `route` lowers to typed pattern/conditional branches.
* `?` lowers to explicit Result propagation.
* colon-led bindings and updates preserve the existing mutability model unless
  the approved design explicitly changes it.
* `derive`/`shift` purity or effect enforcement is implemented in type
  checking only if it is part of the approved semantics.

Use inline compiler test sources or isolated test fixtures. Do not convert
existing application, standard-library, or package `.nv` files in this phase.
Do not modify runtime ABI or backend behavior for syntax-only changes.

**Gate:** lexer/parser tests cover malformed and valid grammar; type-checker
tests cover inference, effects, routes, and errors; lowering/interpreter/NIR
VM/backend tests agree on behavior for the supported targets.

### Phase 2 — Formatter and language-server readiness

Update `noct-fmt` to print/reparse the new AST without changing semantics.
Preserve comments and density distinctions where they remain meaningful.
Update LSP completions, semantic tokens, diagnostics, signature help, and
indentation/formatting handlers to consume the compiler's new syntax.

**Gate:** formatter output is AST-equivalent and idempotent; CLI formatting
tests pass; LSP tests cover the new constructs and error locations.

### Phase 3 — VS Code and website

Regenerate TextMate highlighting from compiler metadata; adjust language
configuration, snippets, package contributions, and extension tests. Update
the website's normative syntax pages and tutorials together. Build and check
the website examples so published samples use one grammar.

**Gate:** the extension compiles and its tests pass; syntax highlighting and
indentation match the parser; website typecheck/build/example checks pass.
This phase must finish before broad `.nv` migration starts.

### Phase 4 — Controlled `.nv` source migration

Only after Phases 1–3 pass, migrate compiler/runtime tests, standard library,
examples, UI packages, and application sources in small dependency-ordered
batches. Use a converter where safe, review ambiguous conversions manually,
and format only after each batch parses. Do not rewrite the unrelated active
UI/runtime worktree while doing the migration.

**Gate:** repository-wide check/build/test passes under the new grammar;
source conversion reports no silently skipped files; representative legacy
programs preserve behavior.

## Validation commands

Run focused checks at each gate, then the workspace gate when migration is
complete:

```text
cargo test -p compiler
cargo test -p noct-fmt
cargo test -p noctivue-lsp
cargo test -p noct-cli --test fmt_v2
cargo run -p compiler --bin gen_syntax_highlighting
```

From `editors/vscode`: `npm run check`, `npm run lint`, and `npm test`.
From `website`: `npm run typecheck`, `npm run check-examples docs`, and
`npm run build`. Final source migration gate: `cargo build --workspace` and
`cargo test --workspace`.

## Explicitly out of scope for this plan

* Rewriting all `.nv` files before compiler, editor, and website readiness.
* Changing native runtime ABI or renderer behavior as a side effect of syntax
  sugar.
* Rewriting or migrating GUI libraries before the approved DSL and toolchain
  gates pass.
* Importing option 11's unrestricted relational/backtracking execution model.
