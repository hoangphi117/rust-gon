# ADR 0006: Authentication, Personal API Keys, and User Link Management

- **Status:** Accepted
- **Date:** 2026-12-16
- **References:** [Design Doc](../design-doc.md) (Sections 4, 7, 13), [OpenAPI](../api/openapi.yaml), [Implementation Plan](../plans/auth-api-keys-link-management.md)

## Context

`rust-gon` previously supported anonymous link creation (`POST /urls`), redirects (`GET /{code}`), click analytics (`GET /urls/{code}/stats`), and QR generation (`GET /urls/{code}/qr`), with a nullable `user_id UUID` column and `(user_id, created_at DESC)` index already prepared in PostgreSQL. To let users manage their own links (`GET /urls`, `DELETE /urls/{code}`) and integrate programmatically via API keys, we need a secure, modern authentication and authorization layer.

## Decisions

1. **Hybrid Access Model for `POST /urls`:**
   - Unauthenticated visitors can still shorten URLs (`user_id = NULL`, IP rate-limited).
   - Authenticated users (via session cookie or API key) automatically own created links (`user_id = Some(user.id)`), enabling listing (`GET /urls`) and deletion (`DELETE /urls/{code}`).
   - Management endpoints (`GET /auth/me`, `GET /urls`, `DELETE /urls/{code}`, `/api-keys`) require authentication (`401 Unauthorized`).
2. **Password Security (`Argon2id`):**
   - Passwords (`8..=128` characters) are hashed using `Argon2id` with a per-user random salt (`argon2` crate, pure Rust).
   - Emails are normalized to trimmed lowercase; `POST /auth/login` returns a generic `401 invalid email or password` to prevent account enumeration.
   - `POST /auth/register` and `POST /auth/login` are protected by the Redis token-bucket rate limiter.
3. **Web Session Security (`HttpOnly` Access JWT + Refresh Token Rotation):**
   - Short-lived HS256 Access JWT (15 minutes, signed with fail-fast `JWT_SECRET`) stored in `rg_access` cookie (`HttpOnly; SameSite=Lax; Path=/`).
   - 32-byte CSPRNG opaque Refresh Token (7 days) stored as `SHA-256` hash in PostgreSQL `refresh_tokens` and sent via `rg_refresh` cookie (`HttpOnly; SameSite=Lax; Path=/auth`).
   - `Secure` cookie attribute is controlled by `COOKIE_SECURE` (`false` in local HTTP dev, `true` in HTTPS production).
   - **Reuse Detection:** Presenting an already-revoked refresh token at `POST /auth/refresh` revokes all active refresh tokens for that user and returns `401`.
4. **Personal API Keys (`Authorization: Bearer rg_...`):**
   - 32-byte CSPRNG token prefixed with `rg_`, returned in plaintext **once** at creation (`POST /api-keys`).
   - Only `key_prefix` (for UI display) and `SHA-256(key)` are persisted in PostgreSQL `api_keys`.
   - Revoked keys (`revoked_at IS NOT NULL`) are rejected immediately with `401`.
5. **Cursor Pagination (`GET /urls`) & Hard Delete (`DELETE /urls/{code}`):**
   - `GET /urls?limit=20&cursor=...` (max `limit=100`) uses opaque base64url keyset cursors `(created_at, short_code)` leveraging the existing `(user_id, created_at DESC)` index for O(1) page seeks.
   - `DELETE /urls/{code}` hard-deletes `WHERE short_code = $1 AND user_id = $2`, immediately invalidates Redis cache (`cache.delete(code)`) so subsequent redirects return `404`, and returns `204 No Content`. Non-existent or non-owned codes both return `404` to prevent IDOR existence leakage.
6. **Reserved Paths:**
   - Add `"auth"` and `"api-keys"` to `RESERVED_ALIASES` in `rust-gon-core::domain` so custom aliases never shadow authentication or API key routes.

## Verification Results

- `make lint`: `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings` passed with 0 warnings.
- `make test`: full Rust workspace passed against real PostgreSQL, Redis, RabbitMQ, and ClickHouse (`rust-gon-core`: 56 passed, `rust-gon-api` unit: 3 passed, `http_api`: 15 passed including cookie auth/refresh rotation/reuse detection, password change with session rotation, personal API key lifecycle, cursor pagination, cache invalidation on delete, owner-only stats enforcement, and IDOR protection; `rust-gon-infra` Postgres auth & URL repos: 8 passed, plus Redis/RabbitMQ/ClickHouse/worker suites).
- `make web-lint`, `make web-test`, `make web-build`: `tsc -b --noEmit` passed, 24 Vitest tests across 4 files passed, Vite production bundle built cleanly.
- `docker compose config -q` (both `.env.dev.example` and `.env.prod.example`): valid.
