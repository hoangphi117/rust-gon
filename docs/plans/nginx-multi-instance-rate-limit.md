# Multi-Instance Nginx Load Balancing & Rate Limiter Implementation Plan

> **For Agent:** REQUIRED SUB-SKILL: Use `executing-plans` (do NOT use `subagent-driven-development`). After writing tests for each TDD task, **stop for user review** before writing implementation code. All docs, code, comments, and commit messages must be in **English**. Follow Section 15 of `docs/design-doc.md` for branch naming, Conventional Commits, and focused PRs.

**Goal:** Scale `rust-gon-api` to 2+ stateless replicas behind Nginx load balancing and add a custom-built, testable application-level Token Bucket rate limiter for `POST /urls` returning `429 Too Many Requests` + `Retry-After` (while protecting `GET /{code}` at Nginx edge and blocking public `/metrics`).

**Architecture:** Build a pure `TokenBucket` rate limiter with an injectable `Clock` trait in `rust-gon-core` (for deterministic `FakeClock` TDD), back it with an atomic Redis Lua `RedisRateLimiter` in `rust-gon-infra` (fail-open on Redis outages) so limits apply globally across N API replicas, attach it as an Axum middleware in `rust-gon-api` on `POST /urls`, and configure Nginx (`resolver 127.0.0.11`, `location = /metrics { deny all; }`) + Docker Compose (`deploy.replicas: 2`) + Prometheus `dns_sd_configs`. Keep in-process `SingleFlight` for stampede protection (negligible worst-case 2–3 DB queries on miss).

**Tech Stack:** Rust (Axum, Tokio), Redis (atomic Lua via `redis` crate), Nginx (`1.31-alpine`), Docker Compose, Prometheus, k6.

**Locked Spec References:**
- [docs/design-doc.md](../design-doc.md) (Sections 4, 5, 8, 11, 12, 13, 14, 15)
- [docs/api/openapi.yaml](../api/openapi.yaml) (`429` + `Retry-After` header)
- [AGENTS.md](../../AGENTS.md)

---

## Locked Spec Decisions (Completed Before Coding)

1. **Stampede Protection:** Keep in-process `SingleFlight` in `rust-gon-core` (with 2–3 API instances, worst-case 2–3 DB queries on cache miss avoids distributed lock latency/complexity; document in ADR 0003).
2. **Rate Limiter Algorithm & Shared State:** Custom **Token Bucket** in `rust-gon-core` (`Clock` trait + `FakeClock` TDD, per Ponytail learning exception) + atomic **Redis Lua** implementation in `rust-gon-infra` for N replicas.
3. **Scope, Env Vars & Resilience:** App-level rate limit on `POST /urls` with `RATE_LIMIT_RPS=10` and `RATE_LIMIT_BURST=20`, returning `429` + `Retry-After` (whole seconds >= 1), **fail-open** on Redis error (`rate_limit_requests_total{decision="error"}`). `GET /{code}` protected by Nginx edge `limit_req_zone`.
4. **Client IP & Multi-Instance Topology:** Extract client IP from `X-Real-IP` (set by Nginx from `$remote_addr`), fallback to peer socket IP. Run 2 stateless `api` replicas behind Nginx (`resolver 127.0.0.11`, no fixed host port on `api` when scaled), deny public `/metrics` (`403`) at Nginx, and scrape all replicas internally in Prometheus via `dns_sd_configs`.

---

## PR & Branch Split (Per Section 15)

| PR | Branch | Scope | Tasks |
| --- | --- | --- | --- |
| PR 0 (Spec & Plan) | `docs/docs-nginx-rate-limit` (or commit first before code) | Spec (`design-doc.md`, `openapi.yaml`) + approved plan | Pre-work |
| PR 1 | `feat/core-rate-limiter` | `rust-gon-core` `Clock` + `InMemoryTokenBucket` (TDD) | T1 |
| PR 2 | `feat/infra-redis-rate-limiter` | `rust-gon-infra` `RedisRateLimiter` Lua + real Redis tests | T2 |
| PR 3 | `feat/api-rate-limit-middleware` | `rust-gon-api` middleware (`429` + `Retry-After`), metrics, env vars, HTTP tests | T3 |
| PR 4 | `chore/deploy-nginx-multi-instance` | Nginx LB + `/metrics` `403` + Compose 2 replicas + Prometheus `dns_sd_configs` + k6 + ADR 0003 | T4, T5 |

---

## Dependency Graph

```text
Spec & Plan Commit (design-doc.md, openapi.yaml, this plan)
 └──► T1 (Core: Clock + InMemoryTokenBucket — Pure TDD with FakeClock)
       └──► T2 (Infra: RedisRateLimiter atomic Lua — Real Redis integration tests)
             └──► T3 (API: Axum middleware for POST /urls -> 429 + Retry-After + metrics + env)
                   └──► T4 (Deploy: Nginx LB + 2 API replicas + block /metrics + Prometheus dns_sd)
                         └──► T5 (Verify: multi-instance smoke test + k6 + ADR 0003)
```

---

## Bite-Sized Tasks

### Task 1: Domain `Clock` Trait & Custom `TokenBucket` Rate Limiter (`rust-gon-core`)
**Dependencies:** Approved spec & plan.
**Files:**
- Create: `backend/crates/core/src/rate_limiter.rs`
- Modify: `backend/crates/core/src/lib.rs` (export `pub mod rate_limiter;`)

**Step 1 (TDD RED — stop for user review before Step 3):**
Write unit tests using a deterministic `FakeClock`:
- Allows requests up to `burst` capacity immediately.
- Rejects the `(burst + 1)`-th request at the same instant with `RateLimitDecision::Denied { retry_after }` (`retry_after >= 1s`).
- Refills tokens proportionally when `FakeClock` advances, allowing subsequent requests.
- Caps refilled tokens at `burst` capacity even after long idle periods.
- Isolates buckets per client key (client A hitting limit does not block client B).

**Step 2: Verify RED:**
Run: `rtk make test` -> Expected: FAIL (`not yet implemented`).

**Step 3–4 (GREEN & Verify):**
Implement `Clock`, `SystemClock`, `RateLimitConfig`, `RateLimitDecision`, `RateLimitError`, `RateLimiter` trait, and `InMemoryTokenBucket`.
Run: `rtk make test` and `rtk make lint` -> Expected: PASS, 0 warnings.

---

### Task 2: Distributed `RedisRateLimiter` (`rust-gon-infra`)
**Dependencies:** T1.
**Files:**
- Create: `backend/crates/infra/src/redis_rate_limiter.rs`
- Modify: `backend/crates/infra/src/lib.rs` (export `pub mod redis_rate_limiter;`)
- Create: `backend/crates/infra/tests/redis_rate_limiter.rs`

**Step 1 (Integration Tests — stop for user review before implementation):**
Write integration tests against real Redis:
- Allows up to `burst` requests for a key, then denies with positive `retry_after`.
- Two separate `RedisRateLimiter` instances sharing the same Redis enforce the combined limit (simulating 2 API replicas).
- Refills after waiting for refill interval.

**Step 2–4 (Implement & Verify):**
Implement atomic Redis Lua token bucket script (`HMGET` + refill calculation + `HMSET` + `PEXPIRE`) implementing `rust_gon_core::rate_limiter::RateLimiter`.
Run: `rtk make test` and `rtk make lint` -> Expected: PASS, 0 warnings.

---

### Task 3: Axum Rate-Limit Middleware, Env Vars & `429` Response (`rust-gon-api`)
**Dependencies:** T1, T2.
**Files:**
- Modify: `.env.dev.example`, `.env.prod.example`, `docker-compose.yml` (add `RATE_LIMIT_RPS=10`, `RATE_LIMIT_BURST=20`)
- Create: `backend/crates/api/src/rate_limit.rs`
- Modify: `backend/crates/api/src/lib.rs` (attach middleware to `POST /urls`, add `rate_limiter` to `AppState`)
- Modify: `backend/crates/api/src/main.rs` (read `RATE_LIMIT_RPS`, `RATE_LIMIT_BURST` in `Config::from_env()`, wire `RedisRateLimiter`)
- Modify: `backend/crates/api/src/metrics.rs` (add `rate_limit_requests_total{decision="allowed|denied|error"}`)
- Modify: `backend/crates/api/tests/http_api.rs`

**Tests First (Integration tests — stop for user review):**
- Burst of `POST /urls` from the same `X-Real-IP` returns `201` up to burst, then `429` with `Retry-After` header and JSON `ErrorResponse`.
- Requests from a different `X-Real-IP` still succeed with `201`.
- `GET /{code}` is not blocked by the `POST /urls` bucket.
- Fail-open: when `RateLimiter` returns `Err(RateLimitError)`, `POST /urls` still succeeds (`201`) and increments error metric.

**Verification:**
- `rtk make config` (dev & prod)
- `rtk make test`
- `rtk make lint`

---

### Task 4: Multi-Instance Nginx Load Balancing & Hardening (`deploy/` & Compose)
**Dependencies:** T3.
**Files:**
- Modify: `deploy/nginx/nginx.conf` (add Docker DNS `resolver 127.0.0.11 valid=10s`, proxy to `api:8080`, tune edge `limit_req_zone`, add `location = /metrics { deny all; }`, pass `X-Real-IP` & `X-Forwarded-For`)
- Modify: `docker-compose.yml`, `docker-compose.dev.yml`, `docker-compose.prod.yml` (run 2 stateless `api` replicas behind Nginx; remove conflicting fixed host port on `api` when scaled)
- Modify: `deploy/observability/prometheus.yml` (scrape all `api` replicas via `dns_sd_configs`)

**Verification:**
- `rtk make config` (both `ENV=dev` and `ENV=prod`)
- Verify `GET http://127.0.0.1:80/metrics` returns `403` through Nginx while Prometheus scrapes all `api` replicas internally (`health: up`).

---

### Task 5: Multi-Instance Verification, k6 Load Test & ADR 0003
**Dependencies:** T4.
**Files:**
- Modify: `loadtest/redirect.js` (support testing through Nginx `http://nginx:80`)
- Modify: `docs/adr/0003-nginx-lb-and-rate-limiting.md` (append measured verification results)
- Modify: `docs/design-doc.md` (update measured numbers if changed)

**Verification:**
- `rtk make test`
- `rtk make lint`
- `rtk make loadtest` against 2-replica Nginx stack
- Verify `POST /urls` `429` rate limit applies consistently across both `api` replicas behind Nginx.
