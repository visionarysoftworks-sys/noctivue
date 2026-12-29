# Noctivue Language Change: Implementation Plan

Status: planning only, 2026-12-29. The LanePulse example in
`trial/lane_pulse.nv` is a design draft, not approved syntax or compilable
source. This plan defines the implementation sequence and expected touchpoints;
it does not authorize broad `.nv` source migration yet.

## Goal and ordering

Implement the proposed Noctivue surface demonstrated by LanePulse, then bring
the compiler, formatter, language server, VS Code extension, and documentation
website into agreement. Only after those are complete and validated should
existing `.nv` applications, libraries, examples, and packages be migrated.

Required sequence:

1. Approve the grammar and semantic contract.
2. Implement and test the language/compiler core.
3. Update formatting and language-server behavior.
4. Update VS Code support and the documentation website.
5. Migrate existing `.nv` sources in controlled batches.

The new syntax work is a prerequisite to the requested source migration; it
does not replace the separate systems-language/runtime requirements in
`trial/findings1.md` and `trial/RUNTIME_NATIVE_IN_NOCTIVUE.md`.

## Design decisions to settle before implementation

`trial/lane_pulse.nv` illustrates these choices, but the following still need
explicit approval and a normative grammar. Record the approved contract in a
new `trial/noctivue_language_spec.md` before compiler implementation; then
publish its user-facing form in the website docs.

* **Colon roles:** define the parse contexts for body separators, local
  bindings, mutable updates, field/type declarations, named arguments, and
  route rows. Keep `==` as equality. Specify how a type annotation and a
  binding/update are disambiguated.
* **Declarations and effects:** define `archetype`, `state`, `derive`,
  `shift`, `model`, `pulse`, `surface`, and `bind`; identify which are core
  language constructs and which lower to UI library/compiler-generated code.
  Decide whether `derive` enforces purity and what `shift` is allowed to call.
* **Routes:** define pattern matching, guard purity, ordered first-match
  behavior, exhaustiveness, unreachable-case diagnostics, and nested routes.
  Keep routes finite and lower them to existing match/conditional operations;
  do not silently adopt general relational search.
* **Pipelines:** specify precedence and define `value |> f(extra)` exactly as
  a call with a fixed argument order. It must not imply parallel work or hide
  errors/effects.
* **Errors:** define the type and control-flow rules for `?`, `Result`,
  explicit `.Ok`/`.Err` handling, and early return. Avoid overlapping
  propagation/branch mechanisms such as multiple implicit “then” rails.
* **State and callbacks:** define local `let`/`var`, state mutation,
  reactivity boundaries, and callback capture/lifetime semantics.
* **Compatibility:** choose a migration window or a single breaking grammar
  transition. Never silently parse both grammars with different meanings in
  one file.

Before freezing the spec, check reserved-word collisions against current
identifiers and packages. `derive` is already a lexer keyword; the proposed
vocabulary must be reconciled with `compiler/src/lexer/meta.rs` and current
website docs rather than added twice.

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
| Analysis, formatting, CLI | `compiler/src/analysis.rs`, `noct-fmt/src/lib.rs`, `noct-cli/src/cmd_fmt.rs`, `noct-cli/tests/fmt_v2.rs` | Formatter round trips, syntax-aware analysis, and the public `noct fmt` path |
| Language server | `noctivue-lsp/src/handlers/completion.rs`, `editing.rs`, `tokens.rs`, `signatures.rs`, `worker.rs`, `convert.rs`, plus `noctivue-lsp/tests/` | Completion, semantic tokens, diagnostics, signature help, on-type indentation, and formatting |
| VS Code | `compiler/src/tools/gen_syntax_highlighting.rs`, `editors/vscode/syntaxes/noctivue.tmLanguage.json`, `editors/vscode/language-configuration.json`, `editors/vscode/snippets/noctivue.code-snippets`, `editors/vscode/package.json`, `editors/vscode/src/test/suite/extension.test.ts` | Generated highlighting, colon/indent behavior, snippets, keyword treatment, and extension regression tests |
| Website | `website/docs/reference/syntax.md`, `website/docs/language/writing-styles.md`, `values-and-variables.md`, `functions.md`, `control-flow.md`, `enums-and-match.md`, `options-and-results.md`, `operators.md`, `structs.md`, `modules.md`, relevant start/guides pages, `website/scripts/check-examples.cjs`, and `website/sidebars.ts` if pages move | Normative syntax, examples, tutorials, density guidance, executable-example discovery, and navigation |

The syntax highlighter JSON is generated from compiler token metadata; update
the generator/input table and regenerate the JSON rather than hand-maintaining
two keyword inventories.

## Phases and gates

### Phase 0 — Freeze the language contract

Write the normative grammar and a concise semantics record for every decision
above. Use LanePulse plus a small corpus covering declarations, nested
routes, closures, errors, loops, modules, generics, and a UI surface.

**Gate:** reviewers can determine the AST and behavior of each example without
guessing. No production source migration begins.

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
* Treating UI `surface` syntax as settled merely because it appears in
  LanePulse.
* Importing option 11's unrestricted relational/backtracking execution model.
