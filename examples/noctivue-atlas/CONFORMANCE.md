# Atlas conformance baseline

Scores are provisional per-area maturity ratings, not a single project grade.
`Untested` means Atlas has not gathered evidence for the area; it is not a
zero and does not imply support or failure. Scores should change only when
tests or reproducible tool runs add evidence.

| Area | Score | Evidence and current limit |
| --- | ---: | --- |
| Workspace/package resolution | 8/10 | `noct check` validates the workspace; all three member test suites resolve the `atlas_engine` → `atlas_domain` dependency. Registry dependencies and publishing are not exercised. |
| Source-level domain semantics | 7/10 | Interpreter tests cover structs, enums, `Option`, `Result`, `match`, `??`, and legal/illegal incident transitions. The domain is intentionally small. |
| Error propagation | 7/10 | Workflow tests exercise `?` propagation for invalid IDs and empty owners. Broader error composition is not covered. |
| CLI execution | 7/10 | `noct run --package atlas_cli` prints a resolved incident summary through the interpreter. Argument parsing and interactive I/O are not covered. |
| Native backend | 2/10 | `noct build --workspace` builds the domain and engine members but fails compiling the CLI dependency graph: Cranelift does not yet lower NIR `StructNew` in `create_incident`. |
| NIR VM parity | Untested | No Atlas-specific VM execution comparison yet. |
| LLVM parity | Untested | No Atlas-specific LLVM execution comparison yet. |
| WASM parity/host boundary | Untested | Atlas does not yet exercise the provisional core-WASM ABI. |
| Persistence, HTTP, observability | Untested | No storage or service boundary is implemented. |
| UI rendering/platform packaging | Untested | No visible-pixel renderer or desktop/mobile/browser application is implemented. |

## Reproduce the current evidence

Run these commands from this directory with the repository's `noct` CLI:

```text
noct check
noct test
noct run --package atlas_cli
noct build --workspace
```

The first three currently pass. The last is an intentional backend probe and
currently fails at `StructNew`; do not treat interpreter success as native
backend parity.
