# Implementation Plan: Auth, Personal API Keys & Link Management

- **Branch:** `feat/api-web-auth-link-mgmt`
- **Spec:** `docs/design-doc.md`, `docs/api/openapi.yaml`, `docs/adr/0006-auth-api-keys-link-management.md`
- **Rules:** Pure Rust (`rustls`, no OpenSSL), TDD for core auth/cursor/validation logic, real Postgres/Redis integration tests, English-only docs/code/comments/errors, verified via `rtk make fmt`, `rtk make lint`, `rtk make test`, `make web-lint`, `make web-test`, `make web-build`.

---

### Task 1: Core Auth Primitives, Cursor Codec & Domain Updates (`rust-gon-core`) — TDD First
**Dependencies:** None.
**Files:**
- Modify: `backend/Cargo.toml`, `backend/crates/core/Cargo.toml` (add `argon2`, `base64`, `jsonwebtoken`, `rand`)
- Create: `backend/crates/core/src/auth.rs` (`User`, `ApiKeySummary`, `NewApiKey`, `AuthError`, `validate_email`, `validate_password`, `validate_api_key_name`, `hash_password`, `verify_password`, `generate_api_key`, `generate_refresh_token`, `hash_token`, `JwtService` HS256 15m, `AuthRepository` trait, `Cursor` encode/decode)
- Modify: `backend/crates/core/src/domain.rs` (add `"auth"` and `"api-keys"` to `RESERVED_ALIASES`; extend `UrlRepository` with `user_id: Option<Uuid>` on create, `list_by_user(user_id, limit, cursor)`, and `delete_by_user(short_code, user_id) -> Result<bool, StorageError>`)
- Modify: `backend/crates/core/src/service.rs` (pass `user_id: Option<Uuid>` through create methods; add `list_user_urls` and `delete_user_url` which hard-deletes from repo and invalidates Redis cache)
- Modify: `backend/crates/core/src/lib.rs` (export `pub mod auth;`)

**Tests First:**
- Email normalization/validation, password length (`8..=128`), API key name validation (`1..=64`).
- `Argon2id` hash + verify roundtrip and wrong-password rejection.
- `JwtService` sign/verify roundtrip, wrong-secret rejection, expired token rejection.
- API key (`rg_...`) and refresh token (`rgr_...`) format + deterministic SHA-256 hashing.
- Cursor encode/decode roundtrip and malformed cursor rejection.
- `CachedUrlService::delete_user_url` invalidates positive cache entry on successful delete.

**Verification:** `rtk make test`, `rtk make lint`.

---

### Task 2: Postgres Auth & Link Management Persistence (`rust-gon-infra`)
**Dependencies:** Task 1.
**Files:**
- Create: `backend/migrations/20261216000001_create_auth_tables.sql` (`users`, `refresh_tokens`, `api_keys`, FK `urls.user_id -> users(id) ON DELETE SET NULL`)
- Create: `backend/crates/infra/src/postgres_auth.rs` (`PostgresAuthRepository` implementing `AuthRepository`: user CRUD, refresh token insert/rotate/revoke/revoke_all_for_user, API key create/list/authenticate/revoke)
- Modify: `backend/crates/infra/src/postgres.rs` (update `PostgresUrlRepository` for `user_id` on insert, keyset-paginated `list_by_user`, and owner-scoped `delete_by_user`)
- Modify: `backend/crates/infra/src/lib.rs` (export `pub mod postgres_auth;`)
- Create: `backend/crates/infra/tests/postgres_auth_repo.rs` (real Postgres tests for register/duplicate email, refresh token rotation + reuse-revocation, API key create/auth/revoke)
- Modify: `backend/crates/infra/tests/postgres_url_repo.rs` (real Postgres tests for `list_by_user` cursor pagination and owner-scoped `delete_by_user`)

**Verification:** `rtk make test`, `rtk make lint`.

---

### Task 3: Auth Middleware, Cookies, API Key Auth & HTTP Endpoints (`rust-gon-api`)
**Dependencies:** Task 2.
**Files:**
- Modify: `backend/crates/api/Cargo.toml` (add `axum-extra` with `cookie` feature or parse/set `Cookie` / `Set-Cookie` cleanly)
- Create: `backend/crates/api/src/auth.rs` (`AuthUser`, `OptionalAuthUser` Axum extractors supporting `Authorization: Bearer rg_...` and `rg_access` cookie; `POST /auth/register`, `POST /auth/login`, `POST /auth/refresh`, `POST /auth/logout`, `GET /auth/me`, `POST /api-keys`, `GET /api-keys`, `DELETE /api-keys/{id}`)
- Modify: `backend/crates/api/src/lib.rs` (add `auth_repo`, `jwt_service`, `cookie_secure` to `AppState`; wire auth & API key routes with rate limiting on `/auth/register` and `/auth/login`; update `POST /urls` with `OptionalAuthUser`; add `GET /urls` and `DELETE /urls/{code}`)
- Modify: `backend/crates/api/src/main.rs` (read fail-fast `JWT_SECRET` and `COOKIE_SECURE` in `Config::from_env()`)
- Modify: `.env.dev.example`, `.env.prod.example`, `.env.dev`, `docker-compose.yml`, `.github/workflows/backend.yml` (add `JWT_SECRET`, `COOKIE_SECURE`)
- Modify: `backend/crates/api/tests/http_api.rs` (integration tests for full register/login/refresh/reuse-detection/logout cookie flow, API key Bearer auth + revoke, `GET /urls` pagination, `DELETE /urls/{code}` + immediate `404` on redirect, and cross-user IDOR returning `404`)

**Verification:** `rtk make config` (dev & prod), `rtk make test`, `rtk make lint`.

---

### Task 4: Frontend Auth, API Keys Manager & My Links (`web/`)
**Dependencies:** Task 3, `docs/api/openapi.yaml`.
**Files:**
- Run `npm run generate:api` to sync `web/src/api/schema.d.ts` from `docs/api/openapi.yaml`.
- Modify: `web/src/api/client.ts` & `web/src/api/client.test.ts` (`credentials: 'include'`, silent refresh on `401`, typed functions for auth, API keys, `listUserUrls`, `deleteShortUrl`)
- Modify: `web/src/lib/errors.ts` (map auth/API-key errors to user-friendly messages)
- Create: `web/src/components/AuthModal.tsx` (Sign In / Create Account modal with inline validation errors)
- Create: `web/src/components/ApiKeysModal.tsx` (create key, one-time copy display, list keys, revoke key)
- Modify: `web/src/App.tsx`, `web/src/styles/app.css`, `web/src/App.test.tsx` (topbar auth state, API Keys button, **My Links** backed by `GET /urls` with Load More + Delete button when authenticated, seamless fallback to browser Recent Links when anonymous)
- Modify: `web/vite.config.ts` (proxy `/auth` and `/api-keys` to `http://localhost:80` for host dev mode)

**Verification:** `make web-lint`, `make web-test`, `make web-build`.

---

### Task 5: End-to-End Verification & ADR 0006 Update
**Dependencies:** Task 4.
**Files:**
- Modify: `docs/adr/0006-auth-api-keys-link-management.md` & `docs/adr/README.md` (mark `Accepted` and record verified results)

**Verification:** `rtk make fmt`, `rtk make lint`, `rtk make test`, `make web-lint`, `make web-test`, `make web-build`, live smoke test via Nginx.
