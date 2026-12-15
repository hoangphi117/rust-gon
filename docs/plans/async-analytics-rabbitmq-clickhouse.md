# Async Click Analytics (RabbitMQ + Worker + ClickHouse) Implementation Plan

> **For Agent:** REQUIRED SUB-SKILL: Use `executing-plans` (do NOT use `subagent-driven-development`). After writing tests for each TDD task, **stop for user review** before writing implementation code. All docs, code, comments, and commit messages must be in **English**. Follow Section 15 of `docs/design-doc.md` for branch naming, Conventional Commits, and focused PRs.

**Goal:** Record click events asynchronously from `GET /{code}` via RabbitMQ (`lapin`) and `rust-gon-worker` into ClickHouse (`MergeTree`) without degrading redirect `p(99) < 20ms`, and expose `GET /urls/{code}/stats`.

**Architecture:** Define `ClickEvent`, IP hashing helper, `EventPublisher`, `ClickStats`, and `AnalyticsRepository` traits in `rust-gon-core`. Implement `RabbitMqEventPublisher` / consumer (`lapin` with `rustls`) and `ClickHouseAnalyticsRepository` (HTTP interface with `rustls`) in `rust-gon-infra`. Wire a bounded non-blocking `mpsc` dispatcher (`try_send`, fail-open) and `GET /urls/{code}/stats` in `rust-gon-api`, and implement the batched write-before-ack consumer loop in `rust-gon-worker`.

**Tech Stack:** Rust (Axum, Tokio, `lapin` + `rustls`, `sha2`, `reqwest` + `rustls`), RabbitMQ (`4.4.1-management-alpine`), ClickHouse (`26.3.64.3-alpine`), Docker Compose, k6.

**Locked Spec References:**
- [docs/design-doc.md](../design-doc.md) (Sections 2, 4, 5, 9, 11, 12, 13, 14, 15)
- [docs/api/openapi.yaml](../api/openapi.yaml) (`GET /urls/{code}/stats`)
- [docs/adr/0004-async-analytics-rabbitmq-clickhouse.md](../adr/0004-async-analytics-rabbitmq-clickhouse.md)

---

## Dependency Graph

```text
T1 (Core: ClickEvent, hash_ip, EventPublisher, AnalyticsRepository, BatchBuffer — Pure TDD)
 ├──► T2 (Infra: RabbitMQ topology + Publisher/Consumer with lapin — Real RabbitMQ tests)
 ├──► T3 (Infra: ClickHouse DDL migration + ClickHouseAnalyticsRepository — Real ClickHouse tests)
 │     └──► T4 (Worker: rust-gon-worker batched consume -> ClickHouse insert -> ack / DLQ)
 └──► T5 (API: bounded mpsc click publisher on GET /{code} + GET /urls/{code}/stats + metrics)
       └──► T6 (End-to-end verification: Compose + prod build + k6 p(99) < 20ms + update ADR 0004)
```

---

## Bite-Sized Tasks

### Task 1: Domain Analytics Models, IP Hashing & Batch Accumulator (`rust-gon-core`)
**Dependencies:** Approved spec & ADR 0004.
**Files:**
- Modify: `backend/Cargo.toml`, `backend/crates/core/Cargo.toml` (add `sha2`, `hex`)
- Create: `backend/crates/core/src/analytics.rs`
- Modify: `backend/crates/core/src/lib.rs` (export `pub mod analytics;`)

**Tests First (TDD RED — stop for user review before implementation):**
- `hash_ip` produces deterministic 64-char lowercase hex SHA-256 for `(ip, salt)` and differs when salt or IP changes.
- `ClickEvent` serializes/deserializes cleanly to/from JSON with optional `ip_hash`, `user_agent`, `referer`.
- `EventBatcher` triggers flush when `len >= max_batch_size` and resets cleanly on `drain()`.

**Verification:** `rtk make test`, `rtk make lint`.

---

### Task 2: RabbitMQ Publisher & Consumer (`rust-gon-infra`)
**Dependencies:** T1.
**Files:**
- Create: `backend/crates/infra/src/rabbitmq.rs`
- Modify: `backend/crates/infra/src/lib.rs` (export `pub mod rabbitmq;`)
- Create: `backend/crates/infra/tests/rabbitmq_events.rs`

**Tests First (Integration tests against real RabbitMQ — stop for user review):**
- Declares durable exchange `rust_gon.events`, queue `click_events` (routing key `click.recorded`), and DLQ `click_events.dlq`.
- Publishes a `ClickEvent` and consumes the identical event back, verifying manual `ack`.
- Malformed payload `nack(requeue=false)` routes to `click_events.dlq`.

**Verification:** `rtk make test`, `rtk make lint` (update `Makefile` `test` target and `.github/workflows/backend.yml` to include `rabbitmq` + `clickhouse`).

---

### Task 3: ClickHouse Schema & `ClickHouseAnalyticsRepository` (`rust-gon-infra`)
**Dependencies:** T1.
**Files:**
- Create: `backend/migrations/clickhouse/0001_create_click_events.sql` (`MergeTree`, `PARTITION BY toYYYYMM(clicked_at)`, `ORDER BY (short_code, clicked_at)`)
- Modify: `backend/Cargo.toml`, `backend/crates/infra/Cargo.toml` (add `reqwest` with `rustls-tls`, no OpenSSL)
- Create: `backend/crates/infra/src/clickhouse.rs`
- Modify: `backend/crates/infra/src/lib.rs` (export `pub mod clickhouse;`)
- Create: `backend/crates/infra/tests/clickhouse_analytics.rs`

**Tests First (Integration tests against real ClickHouse — stop for user review):**
- `ensure_schema` creates `click_events` idempotently.
- `insert_batch` writes multiple `ClickEvent` rows and `get_stats(code)` returns exact `total_clicks` and `last_clicked_at`.
- `get_stats` for a code with no clicks returns `total_clicks == 0` and `last_clicked_at == None`.

**Verification:** `rtk make test`, `rtk make lint`.

---

### Task 4: Batched Analytics Worker (`rust-gon-worker`)
**Dependencies:** T2, T3.
**Files:**
- Modify: `backend/crates/worker/Cargo.toml`
- Create: `backend/crates/worker/src/lib.rs` (consumer loop: accumulate up to `ANALYTICS_BATCH_SIZE` or `ANALYTICS_FLUSH_INTERVAL_MS`, insert batch to ClickHouse, `ack` only after success, `nack(requeue=true)` + backoff on ClickHouse error, `nack(requeue=false)` to DLQ on JSON parse error)
- Modify: `backend/crates/worker/src/main.rs` (`Config::from_env()` reading `RABBITMQ_URL`, `CLICKHOUSE_URL`, `ANALYTICS_BATCH_SIZE`, `ANALYTICS_FLUSH_INTERVAL_MS`)

**Verification:** `rtk make test`, `rtk make lint`.

---

### Task 5: Non-Blocking Event Publishing & Stats API (`rust-gon-api`)
**Dependencies:** T1, T2, T3.
**Files:**
- Modify: `.env.dev.example`, `.env.prod.example`, `docker-compose.yml` (add `CLICKHOUSE_URL`, `ANALYTICS_IP_SALT`, `ANALYTICS_QUEUE_CAPACITY`, `ANALYTICS_BATCH_SIZE`, `ANALYTICS_FLUSH_INTERVAL_MS`)
- Create: `backend/crates/api/src/analytics.rs` (bounded `mpsc` publisher + `try_send` fail-open + `analytics_events_dropped_total` metric)
- Modify: `backend/crates/api/src/lib.rs`, `backend/crates/api/src/main.rs`, `backend/crates/api/src/metrics.rs` (publish click on `302` redirect, add `GET /urls/{code}/stats`)
- Modify: `backend/crates/api/tests/http_api.rs` (verify `GET /urls/{code}/stats` returns `404` for unknown code, `200` with `0` before clicks, and updated count after worker processes click)

**Verification:** `rtk make config` (dev & prod), `rtk make test`, `rtk make lint`.

---

### Task 6: End-to-End Verification, Prod Build & ADR 0004 Update
**Dependencies:** T4, T5.
**Files:**
- Modify: `docs/adr/0004-async-analytics-rabbitmq-clickhouse.md` (record measured results)
- Modify: `docs/design-doc.md` (update Section 2 if k6 numbers change)

**Verification:**
- End-to-end test: `POST /urls` -> `GET /{code}` (`302`) -> `worker` flushes to ClickHouse -> `GET /urls/{code}/stats` returns `total_clicks >= 1`.
- `rtk make loadtest` on `ENV=prod` verifies redirect `p(99) < 20ms` is preserved with async analytics enabled.
- `rtk make test`, `rtk make lint`.
