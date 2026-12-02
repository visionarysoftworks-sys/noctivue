# Second-team onboarding: reference-crud

This is the M5 "second team, public docs only" drill. A developer who did
not implement the toolchain should be able to stand up the service, run the
gates, and change one route using only the documents in this repository and
the `noct` CLI — no compiler-crate access and no help from the implementers.

## 0. What you need

- Rust 1.98+ (to build `noct` from this checkout) and the binary on `PATH`.
- SQLite (bundled by the interpreter; no system install needed).
- Optional: Docker + Compose for the full container/collector backend (§4).
  The onboarding drill also has a host-native fallback for machines where
  Docker Desktop cannot run alongside the host.

## 1. Build the toolchain from source

```bash
cargo build --workspace
cargo test --workspace
```

Both must exit 0. Test count is recorded in `docs/PROGRESS_SURVEY.md`.

## 2. Understand the app from public docs, in this order

1. `docs/ARCHITECTURE.md` — what the language is, the two memory modes.
2. `docs/TOOLCHAIN.md` §2–3 — the `noct` commands, manifest, lockfile, signing.
3. `docs/MODULES.md` — imports and why stdlib is concatenated in this app.
4. `docs/PHASE5_PRODUCTION.md` — the M4 runtime floor (blocking threads,
   task-local pools) the app is built on.
5. `docs/DEPLOYMENT.md` — the five hard gates and the container rules.
6. `docs/DECISIONS.md` ADR-028/029/030 — stability, error convention, signing.
7. This package's `README.md` and `docs/overview.md` — the run command and
   route table.

## 3. Run and change it locally

From `examples/reference-crud`:

```bash
noct test
noct run <the stdlib file list from README.md> lib/main.nv
```

Try `GET /health`, `GET /items`, `GET /metrics`, `GET /traces`, and
`POST /items` with `name=Ada`. `/metrics` serves a Prometheus counter;
`/traces` returns a raw monotonic span sample and exports it when
`OTEL_EXPORTER_OTLP_ENDPOINT` is set. The deployment gate verifies spans
reach the OTel collector and metrics reach the collector/Prometheus path.

Make one change: add a route by copying `fn health(body: String) -> String`
and adding a `http_server_route` line in `listen_now()`, then re-run
`noct test` and the serve smoke. If it works, you have used the public
surface only.

## 4. Run the full M5 pipeline

From the repository root (the directory containing `Cargo.toml` and
`deploy/`), not from `examples/reference-crud`:

```bash
# Host-native fallback (build, test, audit, run, health, /metrics)
deploy/run-pipeline.sh --host

# Full container + OTel + Prometheus/Grafana path
deploy/run-pipeline.sh --docker
```

It runs `cargo build`, `cargo test`, `noct fmt --check`, `noct lint`,
`noct test`, `noct publish --dry-run`, `noct audit --require-signed
--trusted-keys deploy/trusted.keys.example`, then builds and starts the
containers. A failed gate stops before any image is built.

After it finishes: the app is on `:18080`, the OTel collector on `:4317`/
`:4318`/`:9464`, Prometheus on `:9090`, Grafana on `:3000`.
`docker compose -f deploy/docker-compose.yml logs -f app` shows the service.

## 5. Signing and dependencies

The app is stdlib-only, so its lockfile is `packages: {}` and the audit gate
is vacuously clean. When you add a registry dependency, `noct add` records a
`sha256:` content hash and a `signed_by` key; add that key to a copy of
`deploy/trusted.keys.example` or `noct audit --require-signed --trusted-keys`
will refuse the build. `noct publish` stays `--dry-run` until the registry at
https://github.com/noctivue-language/registry is live.

## 6. Where to ask / what is not ready

Open an issue in this repository. Known open items are recorded in
`docs/PROGRESS_SURVEY.md`: the UI rendering backend, the WASM backend, the
C++ interop tier, and the multi-package workspace are not part of this drill.
