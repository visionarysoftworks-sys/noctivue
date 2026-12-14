# Trial: a Noctivue runtime written in Noctivue

Goal: explore reworking the native runtime so it is written in Noctivue
instead of Rust, removing the Rust/CRT dependency from the SDK (D7).

## Rules

- Everything lives under `trial/`. Do not modify `compiler/`, `interp/`,
  `runtime-native/`, `noct-cli/`, `stdlib/`, `editors/`, or `libs/` while the
  trial runs.
- The trial may fail. Record what the language can and cannot express in
  `FINDINGS.md` instead of working around it in the codebase.
- If a language feature is missing, write the smallest probe that shows it.
- A temporary branch is allowed, but the working tree has active changes from
  other work, so the trial stays on the current branch until it is committed.

## Layout

```
trial/
├── README.md      this file
├── probes/        smallest programs testing the primitives a runtime needs
├── runtime/       the Noctivue runtime sketch
└── FINDINGS.md    results and the language features the runtime requires
```

## Why this matters

A no_std / Noctivue-native runtime is the long-term answer to D7: if the
runtime is compiled from Noctivue sources by the Noctivue backend, the SDK
needs no Rust staticlib, no CRT, and only a bundled linker.
