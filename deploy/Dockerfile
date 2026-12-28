# Build the reference app image from this checkout.
# The runtime image carries the app, the stdlib it imports, and the noct
# binary — no registry cache, no toolchain, no source-control metadata.
FROM rust:1.98-bookworm AS builder
WORKDIR /build
COPY . .
RUN cargo build --release -p noct-cli \
    && mkdir -p /stage/bin /stage/lib/noctivue /stage/app \
    && cp target/release/noct /stage/bin/noct \
    && cp -R stdlib /stage/lib/noctivue/stdlib \
    && cp -R examples/reference-crud/. /stage/app/

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates libsqlite3-0 wget \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --create-home noct
COPY --from=builder --chown=noct:noct /stage /opt/noctivue
USER noct
WORKDIR /opt/noctivue/app

# Health/readiness is GET /health; metrics are GET /metrics.
EXPOSE 18080
CMD ["/opt/noctivue/bin/noct", "run", \
     "../lib/noctivue/stdlib/core/convert.nv", \
     "../lib/noctivue/stdlib/core/compare.nv", \
     "../lib/noctivue/stdlib/option/option.nv", \
     "../lib/noctivue/stdlib/result/result.nv", \
     "../lib/noctivue/stdlib/strings/string.nv", \
     "../lib/noctivue/stdlib/strings/format.nv", \
     "../lib/noctivue/stdlib/testing/assertions.nv", \
     "../lib/noctivue/stdlib/net/http/request.nv", \
     "../lib/noctivue/stdlib/net/http/response.nv", \
     "../lib/noctivue/stdlib/net/http/client.nv", \
     "../lib/noctivue/stdlib/net/http/server.nv", \
     "../lib/noctivue/stdlib/db/sqlite.nv", \
     "../lib/noctivue/stdlib/db/pool.nv", \
     "../lib/noctivue/stdlib/observability/correlation.nv", \
     "../lib/noctivue/stdlib/observability/metrics.nv", \
     "../lib/noctivue/stdlib/observability/tracing.nv", \
     "../lib/noctivue/stdlib/env/variables.nv", \
     "lib/main.nv"]
