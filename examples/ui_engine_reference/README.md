# UI Engine Reference

This is the Noctivue native UI reference project.

Run it with the opt-in new engine:

```powershell
noct run --ui-engine new lib/main.nv
```

Build and run a development executable:

```powershell
noct build --ui-engine new lib/main.nv -o ui-engine-reference-debug.exe
.\ui-engine-reference-debug.exe
```

Build a release executable:

```powershell
noct build --ui-engine new --release lib/main.nv -o ui-engine-reference-release.exe
.\ui-engine-reference-release.exe
```

The project uses keyed declarative surfaces, virtualized list geometry,
Material 3 tokens, native controls/custom rendering, and explicit frame,
layout, hit-test, semantics, paint, and presentation phases. Unsupported
platform/engine combinations return an error instead of silently falling back.
