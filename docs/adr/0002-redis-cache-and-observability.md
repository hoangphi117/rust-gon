# ADR 0002: Redis Cache-Aside Strategy and Prometheus/Grafana Observability

- **Status:** Accepted
- **Date:** 2026-12-15
- **References:** [Design Doc](../design-doc.md) (Sections 2, 8, 11, 12), [Phase 2 Plan](../plans/giai-doan-2.md)

## Context

Phase 2 introduces Redis caching on the redirect path (`GET /{code}`) and Prometheus/Grafana observability to verify the non-functional targets (`redirect p99 < 20ms` on cache hit and `cache hit ratio > 90%`). Several implementation details were left open in the initial design doc and needed explicit decisions.

## Decisions

1. **In-Process `SingleFlight` for Stampede Protection:**
   - Implemented a custom in-process coalescing map (`SingleFlight` in `rust-gon-core`) using `std::sync::Mutex`, `tokio::sync::watch`, and a `Drop` guard (`InFlightGuard`) to clean up keys if a leader future is cancelled.
   - **Rationale:** Phase 2 runs a single API instance; in-process coalescing avoids extra Redis roundtrips and is straightforward to verify with pure unit tests. Distributed Redis locking is deferred to Phase 3 when scaling horizontally behind Nginx.
2. **Fail-Open Cache Resilience:**
   - On Redis read/write errors or timeouts, `CachedUrlService` increments `cache_requests_total{result="error"}` and falls back directly to PostgreSQL instead of returning `500`.
   - **Rationale:** Preserves the 99.9% availability target even during Redis restarts or transient network issues.
3. **TTL Clamping, Negative Caching, and Write-Through Invalidation:**
   - Default positive TTL is `CACHE_TTL_SECS=3600`, clamped to `min(positive_ttl, expires_at - now)` so expired links are not served past their deadline.
   - Missing codes are stored as negative entries (`NEGATIVE_CACHE_TTL_SECS=60`) using a tagged JSON enum (`Hit` / `Negative`) to prevent cache penetration.
   - Successful `POST /urls` calls immediately warm up or invalidate the corresponding cache key so a newly created custom alias is never shadowed by a prior negative cache entry.
4. **Prometheus Metrics & Grafana Provisioning:**
   - Expose `GET /metrics` on `api:8080` via `metrics` + `metrics-exporter-prometheus`.
   - Label HTTP metrics with Axum `MatchedPath` (`/{code}`, `/urls`, `/health`) instead of raw URIs to prevent unbounded label cardinality.
   - Provision Prometheus datasource and `rust-gon-overview` dashboard automatically under `deploy/observability/grafana/provisioning/`.
5. **Compose-Based Integration Testing in `make test`:**
   - Because `make test` executes `cargo test` inside the `api` dev container without mounting the host Docker socket, integration tests run against real `postgres` and `redis` services started via `docker compose up -d --wait postgres redis`.

## Verification Results

- Unit & integration tests (`rtk make test`): **43 passed, 0 failed** (`rust-gon-core`: 29, `rust-gon-infra`: 9, `rust-gon-api`: 5).
- k6 load test (`rtk make loadtest`, 20 VUs, 15s, 190,406 requests): redirect `p(99) = 4.01ms` (`< 20ms`), cache hit ratio `99.99%` (`> 90%`), 0 Redis errors.
