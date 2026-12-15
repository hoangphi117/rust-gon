# ADR 0003: Multi-Instance Nginx Load Balancing and Distributed Rate Limiting

- **Status:** Accepted
- **Date:** 2026-12-15
- **References:** [Design Doc](../design-doc.md) (Sections 4, 5, 8, 11, 12, 15), [ADR 0002](0002-redis-cache-and-observability.md), [Phase 3 Plan](../plans/nginx-multi-instance-rate-limit.md)

## Context

Phase 3 scales `rust-gon-api` horizontally to multiple stateless replicas behind Nginx and introduces application-level rate limiting (`429 Too Many Requests`). This requires resolving several architectural trade-offs before implementation, including revisiting the distributed stampede lock deferred in ADR 0002.

## Decisions

1. **Retain In-Process `SingleFlight` for Stampede Protection (Amends ADR 0002):**
   - Keep the existing in-process `SingleFlight` in `rust-gon-core` rather than introducing a distributed Redis lock.
   - **Rationale:** With 2–3 stateless API replicas, worst-case concurrent misses on a hot key emit at most 2–3 queries to PostgreSQL, which is negligible. Avoiding a distributed lock eliminates extra Redis roundtrips, lock-expiry edge cases, and backoff latency on the redirect hot path.
   - **Trade-off:** If replica count grows significantly in the future (e.g., 20+ instances), cross-instance stampede protection will need to be revisited.
2. **Custom Token Bucket (`Clock` Trait) + Atomic Redis Lua Script:**
   - Implement a self-written Token Bucket in `rust-gon-core` with an injectable `Clock` trait (`FakeClock` for deterministic TDD, per the Section 12 learning exception).
   - Back it with an atomic Redis Lua script (`RedisRateLimiter` in `rust-gon-infra`) so all API replicas enforce a single shared rate limit per client IP.
   - **Trade-off:** Adds one atomic Redis call on rate-limited endpoints; Lua script requires integration testing against real Redis.
3. **Split Rate Limiting by Path & Fail-Open Resilience:**
   - Enforce app-level Redis Token Bucket on `POST /urls` (`RATE_LIMIT_RPS=10`, `RATE_LIMIT_BURST=20`), returning `429 Too Many Requests` with a `Retry-After` header (whole seconds >= 1).
   - Protect `GET /{code}` only at the Nginx edge (`limit_req_zone`) to avoid adding Redis write latency to the redirect hot path.
   - On Redis errors, **fail-open** (allow request, log warning, increment `rate_limit_requests_total{decision="error"}`) to preserve the 99.9% availability target.
4. **Client IP Extraction, Multi-Instance Compose & `/metrics` Hardening:**
   - Extract client IP from `X-Real-IP` (set by Nginx from `$remote_addr`), falling back to peer socket IP when called directly.
   - Scale `api` to 2 stateless replicas behind Nginx using Docker DNS (`resolver 127.0.0.11 valid=10s`, removing fixed host port binding on `api` when scaled).
   - Deny public access to `GET /metrics` at Nginx (`location = /metrics { deny all; }` returning `403`), while Prometheus scrapes all `api` replicas internally on `rust-gon-net` via `dns_sd_configs`.

## Verification Results

- Unit & integration tests (`rtk make test`): **56 passed, 0 failed** (`rust-gon-core`: 37 including 4 `FakeClock` Token Bucket tests, `rust-gon-infra`: 12 including 3 real Redis Lua rate limiter tests, `rust-gon-api`: 7 including `429` + `Retry-After`, client IP isolation, redirect exemption, and fail-open tests).
- Lint (`rtk make lint`): `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings` passed with 0 warnings.
- Multi-instance Nginx LB (`2` healthy `api` replicas behind `nginx:1.31-alpine` with `upstream` + `keepalive 64` + `max_fails=0`):
  - `GET /metrics` via Nginx returns `403`; Prometheus `dns_sd_configs` scrapes `2/2` targets (`health: up`).
  - Burst of 25 `POST /urls` through Nginx triggers `429 Too Many Requests` with `Retry-After: 1` (`22` x `201`, `3` x `429`).
  - k6 load test (`rtk make loadtest`, 20 VUs, 15s, dev): `checks = 100.00%`, redirect **`p(99) = 6.48ms`**, throughput `~8,355 req/s`.
  - Production stack verification (`ENV=prod`, 2 `rust-gon-api:0.1.0` replicas + `nginx:1.31-alpine`):
    - Initial run with `nginx` `cpus: "0.5"` hit Linux CFS CPU throttling (`p(99) = 79.62ms`, `~4,378 req/s`).
    - After raising `nginx` limit to `cpus: "2.0"` in `docker-compose.prod.yml`: `242,672 / 242,672` checks (`100.00%`), `med = 0.91ms`, `p(95) = 2.46ms`, **`p(99) = 4.20ms`** (`< 20ms`), throughput **`~16,089 req/s`** (exceeding Section 3 peak estimate of `12,000 req/s`).
