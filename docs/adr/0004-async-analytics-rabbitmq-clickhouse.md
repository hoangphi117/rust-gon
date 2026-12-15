# ADR 0004: Async Click Analytics via RabbitMQ and ClickHouse

- **Status:** Accepted
- **Date:** 2026-12-15
- **References:** [Design Doc](../design-doc.md) (Sections 2, 4, 5, 9, 11, 12), [OpenAPI](../api/openapi.yaml), [Phase 4 Plan](../plans/async-analytics-rabbitmq-clickhouse.md)

## Context

Phase 4 adds asynchronous click analytics (`App -> RabbitMQ -> Analytics Worker -> ClickHouse`) and a read endpoint `GET /urls/{code}/stats` while keeping redirect latency (`p(99) < 20ms`) unaffected.

## Decisions

1. **Privacy-Safe `ClickEvent` Schema:**
   - Events carry `{ event_id: Uuid, short_code, clicked_at, ip_hash, user_agent, referer }`.
   - Client IP (`X-Real-IP`) is hashed with `SHA-256(ip + ANALYTICS_IP_SALT)` before publishing so raw IP PII is never persisted in RabbitMQ or ClickHouse.
2. **Non-Blocking Publish via Bounded `mpsc` Channel:**
   - `rust-gon-api` enqueues `ClickEvent` using `tokio::sync::mpsc::Sender::try_send` into a bounded channel (`ANALYTICS_QUEUE_CAPACITY=10000`), drained by a background publisher task into RabbitMQ (`lapin`).
   - **Rationale:** Guarantees zero network `await` on `GET /{code}` and prevents unbounded memory growth if RabbitMQ stalls. Full-buffer or publish failures fail-open and increment `analytics_events_dropped_total`.
3. **Durable RabbitMQ Topology, DLQ & Write-Before-Ack Batching:**
   - Durable direct exchange `rust_gon.events`, durable queue `click_events` (routing key `click.recorded`), and DLQ `click_events.dlq` for unparseable payloads (`nack` with `requeue=false`).
   - `rust-gon-worker` batches up to `ANALYTICS_BATCH_SIZE=100` messages or `ANALYTICS_FLUSH_INTERVAL_MS=1000`, flushes the batch to ClickHouse over HTTP (`rustls`), and **only `ack`s** messages after ClickHouse confirms the insert (per ADR #7). On ClickHouse errors, messages are `nack`ed with `requeue=true` and backoff.
4. **ClickHouse `MergeTree` & `GET /urls/{code}/stats`:**
   - Table `click_events` uses `MergeTree` with `PARTITION BY toYYYYMM(clicked_at)` and `ORDER BY (short_code, clicked_at)` for fast per-code aggregation and monthly partition pruning.
   - `GET /urls/{code}/stats` verifies URL existence (`404` if missing) and returns `{ short_code, total_clicks, last_clicked_at }` from ClickHouse (eventually consistent).

## Verification Results

- **Workspace Tests (`rtk make test`):** 70 passed, 0 failed across `rust-gon-core` (40), `rust-gon-infra` (16, including real RabbitMQ DLQ/manual-ack and real ClickHouse `MergeTree` integration tests), `rust-gon-api` (12, including async bounded-queue drop/error tests and `GET /urls/{code}/stats`), and `rust-gon-worker` (2, including batch-size + timer flush, DLQ routing, and ClickHouse-failure requeue).
- **Lint & Format (`rtk make lint`):** `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings` passed with 0 warnings.
- **Production Build & End-to-End (`ENV=prod`):**
  - Built Alpine musl release images (`rust-gon-api:0.1.0`, `rust-gon-worker:0.1.0`) using `rustls` (zero OpenSSL dependency).
  - Verified full pipeline via Nginx (`POST /urls` -> `GET /urls/{code}/stats` `total_clicks=0` -> 3x `GET /{code}` `302` -> RabbitMQ -> `worker` batch flush -> ClickHouse -> `GET /urls/{code}/stats` `total_clicks=3` with RFC 3339 `last_clicked_at`).
- **k6 Redirect Load Test (`rtk make loadtest ENV=prod`, 20 VUs, 15s, async analytics enabled):**
  - **Checks:** `100.00%` (`171,454 / 171,454`, 0 failures)
  - **Throughput:** `11,374.8 req/s`
  - **Redirect `p(99)`:** `5.72ms` (SLA target: `< 20ms`)
