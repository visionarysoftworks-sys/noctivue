# Development architecture

This is the internal contributor guide. The published site in `website/` is
learner-facing; keep implementation details here and in the relevant source
comments.

## Workspace map

The workspace is declared in the root `Cargo.toml`.

| Crate | Responsibility | Start here |
|---|---|---|
| `compiler` | Front end, typed HIR, NIR, diagnostics, module loading, code generation, and editor analysis | `compiler/src/lib.rs` |
| `interp` | Tree-walking execution of type-checked HIR; the behavioral reference for differential tests | `interp/src/lib.rs` |
| `runtime-native` | Native host functions and platform runtime facilities linked by compiled programs | `runtime-native/src/lib.rs` |
| `noct-cli` | `noct` command dispatch and orchestration for running, checking, building, packages, and tools | `noct-cli/src/main.rs` |
| `noct-fmt` / `noct-lint` | Source formatting and lint rules | `noct-fmt/src/` / `noct-lint/src/` |
| `nestpkg` | Shared package, workspace, and lockfile parsing | `nestpkg/src/` |
| `noct-index` | Workspace symbol and import index used by editor tooling | `noct-index/src/` |
| `noctivue-lsp` | Language Server Protocol adapter over compiler/editor services | `noctivue-lsp/src/` |
| `noctivue-web` | Browser-side UI engine core | `noctivue-web/src/` |
| Root package | Workspace-level integration tests | `tests/` |

`stdlib/`, `libs/`, `examples/`, and `website/` contain language packages,
first-party libraries, runnable examples, and the documentation site; they are
not Rust crates.

## Source-to-runtime flow

The CLI loads a `ModuleGraph` first so imports and their diagnostics are known.
It then lexes and parses the joined source, links imports, resolves names, and
type-checks the program into HIR.

```text
.nv files
  -> ModuleGraph / imports
  -> lexer -> parser / AST -> module linking -> resolver -> type checker / HIR
       |                         |                     |
       | `noct ast`              |                     +-> `noct run`
       | (parse and print AST)   |                           -> interp::Interpreter
       |                         |
       +-------------------------+-> `noct run-vm` or `noct build`
                                      -> HIR-to-NIR lowering
                                      -> NIR verifier and backend planner
                                           |-> NIR VM (`noct run-vm`)
                                           |-> Cranelift / LLVM native object
                                           |     -> `runtime-native` + final link
                                           +-> WebAssembly module
```

The core stages live under `compiler/src/`: `lexer/`, `parser/`, `ast/`,
`modules.rs`, `resolver/`, `typeck/`, `hir/`, `nir/`, and `backends/`.
`noct run` intentionally executes HIR in the separate interpreter crate;
`noct run-vm` lowers to NIR and runs the VM; `noct build` lowers to NIR and
selects a code-generation backend. Do not assume a feature works identically
on all three paths: use differential tests when changing observable semantics.

## Where to make a change

| Change | Main extension points |
|---|---|
| Token or syntax form | `compiler/src/lexer/`, `compiler/src/ast/`, `compiler/src/parser/` |
| Imports, names, or type rules | `compiler/src/modules.rs`, `compiler/src/resolver/`, `compiler/src/typeck/`, then HIR as needed |
| Runtime semantics | `interp/src/lib.rs`; update NIR lowering and VM behavior when the feature uses those paths |
| NIR instruction or type | `compiler/src/nir/` including verification, lowering, and VM execution |
| Native or WebAssembly code generation | `compiler/src/backends/`; preserve the shared NIR contract |
| Native runtime import | `compiler/src/backends/cranelift/abi.rs`, `runtime-native/src/`, `runtime-native/tests/abi_contract.rs`, and `trial/RUNTIME_ABI.md` |
| CLI command | Add the command implementation under `noct-cli/src/` and connect it in `noct-cli/src/main.rs` |
| Formatter or lint rule | `noct-fmt/` or `noct-lint/`, with CLI/LSP integration tests as appropriate |
| Package/workspace behavior | `nestpkg/` for shared manifest structures; `noct-cli/` for command policy and fetching |
| Editor behavior | `compiler/src/analysis.rs` for shared semantic queries; `noct-index/` and `noctivue-lsp/` for indexing and protocol integration |

For a language feature, update every execution path that claims to support it.
For a runtime import, keep the compiler declaration, runtime export, ABI
documentation, and drift test in sync. Prefer a focused test at the layer
where the behavior is defined, plus an end-to-end or differential test when
the behavior is visible to users.

## Build and test

From the repository root:

```bash
cargo build --workspace
cargo test --workspace
```

Useful focused suites:

```bash
cargo test -p compiler
cargo test -p interp
cargo test -p runtime-native
cargo test -p noct-cli
cargo test -p noct-cli --test differential
cargo test -p noct-cli --test native_build
cargo test -p noct-cli --test llvm_build
cargo test -p runtime-native --test abi_contract
cargo test --test stdlib_test
```

The interpreter is the semantic reference. The CLI differential suite compares
interpreter, NIR VM, and native execution where the fixture applies. Native
build tests can depend on the host linker and target support; LLVM tests may
also require Clang. Check the test's skip/requirement logic before interpreting
a platform-specific failure.

For website changes, follow `website/README.md`. From `website/`, run:

```bash
npm run check-examples
npm run typecheck
npm run build
```

Set `NOCT_BIN` to the built `noct` executable for example checks when needed.
Every runnable language example must match the current build.

## Debugging the pipeline

Use the CLI to inspect progressively later stages:

```bash
cargo run -p noct-cli -- ast --json path/to/file.nv
cargo run -p noct-cli -- diagnostics --json path/to/file.nv
cargo run -p noct-cli -- run path/to/file.nv
cargo run -p noct-cli -- run-vm path/to/file.nv
cargo run -p noct-cli -- build path/to/file.nv --emit-nir
```

For backend-specific behavior, build with `--backend cranelift`, `--backend
llvm`, or `--backend wasm` where supported. `noct build --explain-backend`
reports the planner's selection; `--emit-object` and `--emit-wasm` help isolate
code generation from final executable linking. A failing native link preserves
its staging directory and reports the path for inspection.

Run a focused Rust test with a name filter, for example:

```bash
cargo test -p compiler sizeof_and_alignof
cargo test -p noct-cli --test differential constants_resolve_forward
```

Use `-- --nocapture` when the test's diagnostic output is needed. Prefer
reproducing a user-visible issue through `noct run`, `noct run-vm`, and
`noct build` before changing backend internals.

## Current constraints

- Noctivue is pre-1.0; syntax, runtime behavior, and internal APIs can change.
- A construct being accepted by the parser or type checker does not prove that
  every runtime or backend implements it. Consult
  `website/docs/reference/status.md` and `website/docs/reference/gaps.md`, then
  verify the relevant execution path.
- `noct run` executes synchronously through the interpreter; task execution is
  not currently shared by every backend. The CLI reports unsupported backend
  cases rather than silently treating them as supported.
- Native linking depends on Cargo and the selected host toolchain. Target
  support is backend-specific; validate the target/backend pair instead of
  assuming host behavior generalizes.

When source, internal plans, and documentation disagree, reproduce behavior
with the current build and focused tests, then update the relevant
implementation, tests, and docs together.
