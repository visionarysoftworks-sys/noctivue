# Noctivue Atlas

Atlas is a multi-package Noctivue project for exercising the language and
toolchain through a small field-incident workflow. Application code and
behavioral tests are written in `.nv`.

The first slice models an incident, validates its lifecycle, and exposes the
workflow through a CLI. It deliberately keeps the domain independent from
storage and HTTP so later slices can add those boundaries without hiding
language or package-resolution failures.

## Run from this directory

```text
noct check
noct test
noct run --package atlas_cli
```

`noct build --workspace` is the next backend gate. The initial workflow uses
the interpreter-supported source subset; native, VM, LLVM, and WASM support
will be recorded per slice rather than inferred from interpreter success.
The first native workspace build currently stops at `StructNew` in
`atlas_domain::incident::create_incident`; see
[`CONFORMANCE.md`](CONFORMANCE.md) for the measured baseline.

Small backend probes live in `conformance/`. Run the scalar VM probe from
`apps/atlas_cli` with `noct run-vm ..\..\conformance\backend_core.nv`. The
storage and GUI model probes compose their corresponding `stdlib/` source
files with the Atlas probe; they exercise interpreter contracts, not native
storage or pixel rendering.

## Current boundaries

- The domain uses lists and monomorphic helpers; it does not assume generic
  functions or Map/Set support.
- No UI renderer is included. `ui-model` work will remain separate from
  visible-pixel/UI-M2 claims.
- M7 package-tier integrations are not represented as working dependencies.
