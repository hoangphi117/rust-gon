# Phase 2 Implementation Plan: Redis Cache + Prometheus/Grafana

- **Spec References:** [docs/design-doc.md](../design-doc.md) (Sections 2, 8, 9, 11, 12, 14), [CLAUDE.md](../../CLAUDE.md), [AGENTS.md](../../AGENTS.md)
- **Scope:** Add a Redis cache-aside layer (TTL, LRU eviction, negative caching, in-process stampede protection, fail-open fallback), Prometheus + Grafana observability (cache hit ratio, redirect p99), and verification via integration tests + k6.
- **Execution Rule:** Use `executing-plans` (do not use `subagent-driven-development`). For every TDD task, **stop after writing tests so the user can review them** before writing implementation code. All docs, code, comments, and error messages must be written in **English**.

---

## 1. Spec Gaps & Contradictions Found in `docs/design-doc.md`

1. **Stampede protection (Section 8):** Mentions *"single-flight/lock"* without specifying in-process vs. distributed.
   - **Plan decision:** Implement **in-process single-flight** (coalescing by `short_code` using `tokio`) in Phase 2 since Phase 2 still runs a single API instance; defer distributed Redis locks to Phase 3 when scaling behind Nginx.
2. **TTL, negative cache, and invalidation policy (Section 8):** No concrete TTL numbers or handling when `POST /urls` creates a custom alias that already exists in the negative cache.
   - **Plan decision:** `CACHE_TTL_SECS=3600` (clamped to `min(TTL, expires_at - now)`), `NEGATIVE_CACHE_TTL_SECS=60`, configurable via env; invalidate/warm up the cache key immediately when `POST /urls` succeeds.
3. **Redis failure behavior (Sections 2 & 12):** Section 2 targets 99.9% availability and Section 12 mentions DB error tests, without specifying fail-open vs. fail-closed for Redis outages.
   - **Plan decision:** **Fail-open** — log a warning, increment `cache_requests_total{result="error"}`, and fall back directly to PostgreSQL.
4. **Integration test runner contradiction (Section 12 vs. Section 14):** Section 12 specifies `Testcontainers`, while `make test` runs `cargo test` *inside the `api` container* (which has no Docker socket to spawn sibling containers).
   - **Plan decision:** Run real Postgres + Redis via `docker compose up -d --wait postgres redis` in `Makefile` and document this clarification in `docs/design-doc.md`.
5. **Prometheus/Grafana ports & provisioning (Sections 11, 13, 14):**
   - [deploy/observability/prometheus.yml](../../deploy/observability/prometheus.yml) already targets `api:8080`, and `domain.rs` reserves `"metrics"`, but [docker-compose.dev.yml](../../docker-compose.dev.yml) does not expose `9090`/`3000` or mount Grafana provisioning files.
   - Note: `GET /metrics` should be blocked at Nginx in Phase 3 so it is only scraped internally on `rust-gon-net`.
6. **Spec filename reference:** Some prompts mention `docs/design.md`, while the single source of truth is [docs/design-doc.md](../design-doc.md).

---

## 2. Dependency Graph & Execution Order

```text
T1 (Update spec, env & Makefile)
 ├──► T2 (Core: UrlCache trait, CacheEntry, SingleFlight — Pure TDD)
 │     └──► T4 (Core: CachedUrlService cache-aside + fail-open — Pure TDD)
 ├──► T3 (Infra: RedisUrlCache — Real Redis integration tests)
 │     └──► T5 (Infra/API: Wire RedisUrlCache + CachedUrlService + POST /urls invalidation)
 └──► T6 (API + Observability: GET /metrics Prometheus + Grafana provisioning + make up)
       └──► T7 (k6 Load Test: verify p99 < 20ms & hit ratio > 90%, update Sections 2 & 3)
```

---

## 3. Detailed Tasks

### Task 1: Update Spec, Environment Variables, and `Makefile`
- **Dependencies:** None (run first).
- **Files / Crates:**
  - `docs/design-doc.md` (document TTL defaults, fail-open policy, in-process single-flight, and Compose-based integration test execution).
  - `.env.dev.example`, `.env.prod.example` (add `CACHE_TTL_SECS`, `NEGATIVE_CACHE_TTL_SECS`, `PROMETHEUS_PORT`, `GRAFANA_PORT`).
  - `docker-compose.yml`, `docker-compose.dev.yml` (pass `CACHE_TTL_SECS`, `NEGATIVE_CACHE_TTL_SECS` to `api`; expose `9090` and `3000` in dev; mount Grafana provisioning).
  - `Makefile` (`test` brings up `postgres` + `redis`; add observability target if needed).
  - `.github/workflows/backend.yml` (add `services: redis:` `redis:8.12.2-alpine3.23` and `REDIS_URL=redis://localhost:6379`).
- **Tests First:** Not required (infrastructure config per Section 12).
- **Verification:**
  - `rtk make config` (both `ENV=dev` and `ENV=prod`)

---

### Task 2: Domain Cache Trait & In-Process Single-Flight (`rust-gon-core`)
- **Dependencies:** T1.
- **Files / Crates:**
  - `backend/crates/core/Cargo.toml` (add minimal `tokio` sync feature for `SingleFlight`, keeping zero Redis/HTTP dependencies).
  - `backend/crates/core/src/cache.rs` (new) and export from `backend/crates/core/src/lib.rs`.
  - Define `CacheEntry { Hit(UrlRecord), Negative, Miss }`, `UrlCache` trait (`get`, `set`, `set_negative`, `delete`), `CacheError`, and a custom-written `SingleFlight` coalescing map keyed by `short_code`.
- **Tests First (TDD — stop for user review before implementation):**
  - `SingleFlight`: 10 concurrent tasks requesting the same `short_code` execute the DB closure **exactly once**, and all 10 receive the same result.
  - `SingleFlight`: 2 different `short_code` keys execute concurrently without blocking each other.
  - `SingleFlight`: when the closure returns an error, all waiters receive the error and the key is removed so subsequent calls can retry.
- **Verification:**
  - `rtk make test`
  - `rtk make lint`

---

### Task 3: Implement `RedisUrlCache` (`rust-gon-infra`)
- **Dependencies:** T1, T2.
- **Files / Crates:**
  - `backend/crates/infra/Cargo.toml` (enable `connection-manager` on `redis` if needed).
  - `backend/crates/infra/src/redis_cache.rs` (new) and export from `backend/crates/infra/src/lib.rs`.
  - `backend/crates/infra/tests/redis_url_cache.rs` (real Redis integration tests).
  - Key format: `url:{short_code}`, tagged JSON or sentinel for negative entries, clamp positive TTL to `expires_at - now`.
- **Tests First (Integration tests — stop for user review before implementation):**
  - `set` followed by `get` returns `CacheEntry::Hit(UrlRecord)`.
  - `get` on missing key returns `CacheEntry::Miss`.
  - `set_negative` followed by `get` returns `CacheEntry::Negative`.
  - Short TTL (1s) expires on real Redis and returns `CacheEntry::Miss`.
  - `delete` removes both positive and negative entries.
- **Verification:**
  - `rtk make test`
  - `rtk make lint`

---

### Task 4: Implement `CachedUrlService` (Cache-Aside + Negative Cache + Stampede + Fail-Open) (`rust-gon-core`)
- **Dependencies:** T2.
- **Files / Crates:**
  - `backend/crates/core/src/service.rs` (new), exported from `lib.rs`.
  - `CachedUrlService` combining `Arc<dyn UrlRepository>`, `Arc<dyn UrlCache>`, `SingleFlight`, and `CacheConfig`.
  - `resolve_redirect(code, now)`: check cache -> on hit check `is_expired(now)` -> on negative return `None` -> on miss/error use `SingleFlight` -> query `UrlRepository::find_active_by_code` -> populate positive or negative cache (ignoring Redis write errors).
  - `create_short_url(...)`: persist via repo, then delete/warm up cache key (fail-open on Redis error).
- **Tests First (TDD — stop for user review before implementation):**
  - Cache hit does not call repository and returns `Some(record)`.
  - Cache miss -> DB hit calls repository once, populates cache, returns `Some(record)`.
  - Cache miss -> DB miss calls repository once, writes `Negative`, second call skips repository.
  - Expired record in cache (`is_expired(now) == true`) returns `None`.
  - Stampede protection: 10 concurrent misses invoke repository only once.
  - Redis error (`Err(CacheError)`) fails open to repository and returns `Some(record)`.
  - Creating a custom alias invalidates/updates any existing negative cache entry.
- **Verification:**
  - `rtk make test`
  - `rtk make lint`

---

### Task 5: Wire `CachedUrlService` into `rust-gon-api` & HTTP Integration Tests
- **Dependencies:** T3, T4.
- **Files / Crates:**
  - `backend/crates/api/src/lib.rs` (update `AppState` and handlers to use `CachedUrlService`).
  - `backend/crates/api/src/main.rs` (update `Config::from_env()` for `REDIS_URL`, `CACHE_TTL_SECS`, `NEGATIVE_CACHE_TTL_SECS`; initialize `RedisUrlCache`).
  - `backend/crates/api/tests/http_api.rs` (end-to-end tests with real Postgres + Redis).
- **Tests First (Integration tests):**
  - `POST /urls` -> `GET /{code}` (populates Redis) -> `GET /{code}` (cache hit returns `302`).
  - `GET /unknown` (populates negative cache) -> `POST /urls` with `alias: "unknown"` -> `GET /unknown` immediately returns `302`.
- **Verification:**
  - `rtk make test`
  - `rtk make lint`

---

### Task 6: Prometheus Metrics (`GET /metrics`) & Grafana Provisioning
- **Dependencies:** T5.
- **Files / Crates:**
  - `backend/Cargo.toml`, `backend/crates/api/Cargo.toml` (add `metrics`, `metrics-exporter-prometheus`).
  - `backend/crates/api/src/metrics.rs` (new) and `backend/crates/api/src/lib.rs` (expose `GET /metrics`, record `http_requests_total`, `http_request_duration_seconds`, `cache_requests_total{result="hit|miss|negative_hit|error"}`).
  - `deploy/observability/grafana/provisioning/datasources/prometheus.yml` (new).
  - `deploy/observability/grafana/provisioning/dashboards/dashboards.yml` & `rust-gon-overview.json` (Cache Hit Ratio %, Redirect Latency p99, RPS, 4xx/5xx).
  - `backend/crates/api/tests/http_api.rs` (verify `GET /metrics` returns `200` with expected metric names).
- **Verification:**
  - `rtk make test`
  - `rtk make lint`
  - `rtk make up` with `observability` profile; verify Prometheus targets are UP and Grafana loads the dashboard.

---

### Task 7: k6 Load Test (Verify Section 2 Targets) & Update Design Doc
- **Dependencies:** T6.
- **Files / Crates:**
  - `loadtest/redirect.js` (seed sample URLs via `POST /urls`, run Zipf/hot-key + miss workload on `GET /{code}`, assert `http_req_duration p(99) < 20ms`).
  - `docs/design-doc.md` (update Sections 2 & 3 with measured benchmarks if they differ from estimates, per Section 12).
- **Verification:**
  - `rtk make loadtest`
  - Verify Cache Hit Ratio > 90% and p99 < 20ms in Grafana / k6 summary.
