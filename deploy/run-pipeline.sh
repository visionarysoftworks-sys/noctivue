#!/usr/bin/env bash
# M5 exit-criterion pipeline: build -> test -> audit -> containerize -> deploy.
# Everything before `docker compose up` is a hard gate: a failed gate stops
# the script before any image is built or deployed (DEPLOYMENT.md §1).
set -euo pipefail

cd "$(dirname "$0")/.."
NOCT="${NOCT:-noct}"
COMPOSE=(docker compose -f deploy/docker-compose.yml)
MODE="${1:-auto}"

if [ "$MODE" = "--host" ]; then
  MODE=host
elif [ "$MODE" = "--docker" ]; then
  MODE=docker
elif [ "$MODE" = "auto" ]; then
  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; then
    MODE=docker
  else
    MODE=host
  fi
elif [ "$MODE" != "docker" ] && [ "$MODE" != "host" ]; then
  echo "usage: deploy/run-pipeline.sh [--host|--docker]" >&2
  exit 2
fi

echo "== build =="
cargo build --workspace

echo "== test =="
cargo test --workspace -- --test-threads=1

echo "== package gates =="
(
  cd examples/reference-crud
  "$NOCT" fmt --check
  "$NOCT" lint
  "$NOCT" test
  "$NOCT" audit --require-signed --trusted-keys ../../deploy/trusted.keys.example
  "$NOCT" publish --dry-run
)

echo "== containerize =="
if [ "$MODE" = "docker" ]; then
  "${COMPOSE[@]}" build
  echo "== deploy =="
  "${COMPOSE[@]}" up -d
else
  echo "Docker is unavailable; using the host-compatible run path."
  (
    cd examples/reference-crud
    "$NOCT" run \
      ../../stdlib/core/convert.nv \
      ../../stdlib/core/compare.nv \
      ../../stdlib/option/option.nv \
      ../../stdlib/result/result.nv \
      ../../stdlib/strings/string.nv \
      ../../stdlib/strings/format.nv \
      ../../stdlib/testing/assertions.nv \
      ../../stdlib/net/http/request.nv \
      ../../stdlib/net/http/response.nv \
      ../../stdlib/net/http/client.nv \
      ../../stdlib/net/http/server.nv \
      ../../stdlib/db/sqlite.nv \
      ../../stdlib/db/pool.nv \
      ../../stdlib/observability/correlation.nv \
      ../../stdlib/observability/metrics.nv \
      ../../stdlib/observability/tracing.nv \
      ../../stdlib/env/variables.nv \
      lib/main.nv
  ) &
  APP_PID=$!
  trap 'kill "$APP_PID" 2>/dev/null || true' EXIT
fi

echo "== health =="
healthy=false
for _ in $(seq 1 24); do
  if curl -fsS http://127.0.0.1:18080/health >/dev/null 2>&1; then
    echo "healthy"
    healthy=true
    break
  fi
  sleep 5
done
if [ "$healthy" != true ]; then
  echo "reference-crud did not become healthy" >&2
  if [ "$MODE" = "docker" ]; then
    "${COMPOSE[@]}" logs app
  elif [ -n "${APP_PID:-}" ]; then
    kill "$APP_PID" 2>/dev/null || true
  fi
  exit 1
fi
curl -fsS http://127.0.0.1:18080/health
echo
echo "== observability =="
app_metrics=$(curl -fsS http://127.0.0.1:18080/metrics)
if ! grep -Eq '^http_requests_total [0-9]+$' <<<"$app_metrics"; then
  echo "reference-crud /metrics did not expose a valid counter sample" >&2
  exit 1
fi
trace_sample=$(curl -fsS http://127.0.0.1:18080/traces)
if [[ "$trace_sample" != reference-crud-1\ scrape\ *ms ]]; then
  echo "reference-crud /traces did not expose its span sample" >&2
  exit 1
fi
echo "app metrics:  http://127.0.0.1:18080/metrics (PASS)"
echo "app trace:     http://127.0.0.1:18080/traces (PASS)"
if [ "$MODE" = "docker" ]; then
  collector_trace_ready=false
  for _ in $(seq 1 24); do
    if "${COMPOSE[@]}" logs --no-color otel-collector 2>/dev/null \
      | grep -Eq 'Name[[:space:]]*:[[:space:]]*scrape'
    then
      collector_trace_ready=true
      break
    fi
    sleep 5
  done
  if [ "$collector_trace_ready" != true ]; then
    echo "OTel collector did not receive the reference-crud span" >&2
    "${COMPOSE[@]}" logs otel-collector
    exit 1
  fi

  collector_metrics_ready=false
  for _ in $(seq 1 24); do
    if collector_metrics=$(curl -fsS http://127.0.0.1:9464/metrics 2>/dev/null); then
      if grep -Eq '^http_requests_total(_total)?(\{[^}]*\})? [0-9]+([.][0-9]+)?$' <<<"$collector_metrics"; then
        collector_metrics_ready=true
        break
      fi
    fi
    sleep 5
  done
  if [ "$collector_metrics_ready" != true ]; then
    echo "OTel collector did not export the reference-crud metric" >&2
    exit 1
  fi

  prometheus_ready=false
  for _ in $(seq 1 24); do
    if curl -fsSG http://127.0.0.1:9090/api/v1/query \
      --data-urlencode 'query=up{job="reference-crud"}' \
      | python3 -c 'import json, sys; result = json.load(sys.stdin)["data"]["result"]; sys.exit(0 if any(sample["value"][1] == "1" for sample in result) else 1)'
    then
      prometheus_ready=true
      break
    fi
    sleep 5
  done
  if [ "$prometheus_ready" != true ]; then
    echo "Prometheus did not report the reference-crud scrape as healthy" >&2
    exit 1
  fi
  curl -fsS http://127.0.0.1:9090/-/ready >/dev/null
  echo "otel traces:   collector received reference-crud span (PASS)"
  echo "otel metrics:  http://127.0.0.1:9464/metrics (PASS)"
  echo "prometheus:    reference-crud scrape (PASS)"
  echo "grafana:       http://127.0.0.1:3000"
else
  echo "otel/prometheus backend: not exercised in host mode"
fi
