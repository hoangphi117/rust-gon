# ADR 0005: Keyed Feistel Obfuscation for Short Code Anti-Enumeration

- **Status:** Accepted
- **Date:** 2026-12-16
- **References:** [Design Doc](../design-doc.md) (Section 7), [Feistel Short Code Plan](../plans/feistel-short-code.md)

## Context

`rust-gon` currently generates auto-assigned short codes by encoding PostgreSQL's monotonic `url_id_seq` directly with canonical Base62 (`0000001`, `0000002`, `0000003`, ...). While collision-free across multiple API instances, sequential output has two production risks:

1. **Sequential enumeration (scraping):** Anyone can iterate `0000001..N` to discover private or unlisted destination URLs shortened by other users.
2. **Volume leakage:** Creating a single short link reveals the exact total number of generated links in the system.

## Decisions

1. **Keyed 4-Round Balanced Feistel Network with Cycle-Walking (`rust-gon-core::id_obfuscator`):**
   - Domain: `[0, 62^7)` (`3,521,614,606,208` values, fitting in 42 bits split into two 21-bit halves `L` and `R`).
   - Key derivation: `key = SHA-256(SHORT_CODE_SECRET)` (32 bytes, reusing existing `sha2` crate with zero new dependencies).
   - Round function: `F(round, right) = u32::from_be_bytes(SHA-256(key || round_u8 || right_u32_be)[0..4]) & 0x1F_FFFF`.
   - Cycle-walking: Because `62^7 < 2^42`, if the 4-round output `>= 62^7`, re-apply the 4-round Feistel until `< 62^7` (expected ~1.25 iterations).
   - **Rationale:** Guarantees a mathematically 1-to-1 bijection (zero collisions between distinct sequence IDs), always produces unpredictable 7-character canonical Base62 codes, is reversible internally with the secret key, and executes in microseconds on CPU.
2. **Strict Domain Bounds (`OutOfRange`):**
   - Inputs `id >= 62^7` return `ObfuscatorError::OutOfRange` rather than falling back to unobfuscated Base62, preserving strict 7-character bijection (~3.52 trillion codes = >100,000 years at 1,000 links/sec).
3. **Fail-Fast `SHORT_CODE_SECRET` Configuration:**
   - `rust-gon-api` requires a non-empty `SHORT_CODE_SECRET` at startup (`Config::from_env()` fails fast if unset or blank) so production deployments cannot silently run with a weak hardcoded key.
4. **Zero-Migration Backwards Compatibility:**
   - All read paths (`GET /{code}`, `GET /urls/{code}/stats`, `GET /urls/{code}/qr`) look up by `short_code` directly rather than decoding `short_code` back to an integer ID, so existing rows in PostgreSQL continue working without migration.
   - `PostgresUrlRepository` retains its `SELECT nextval('url_id_seq')` + `INSERT ... ON CONFLICT DO NOTHING` retry loop for custom-alias collision safety.

## Alternatives Considered

- **CSPRNG 42-bit random + DB retry:** Simpler (no secret key to manage), but relies on probabilistic uniqueness and DB retries as keyspace grows.
- **Shuffled Base62 alphabet / Hashids / Sqids:** Weak against statistical/known-plaintext recovery compared to a keyed SHA-256 Feistel PRF.

## Verification Results

- **Workspace Tests (`rtk make test`):** 82 passed, 0 failed across `rust-gon-core` (50, including 5 new `id_obfuscator` unit + `proptest` bijection/uniqueness tests over `10,000` consecutive IDs and `[0, 62^7)`), `rust-gon-infra` (16, including non-sequential code and custom-alias collision retry in `postgres_url_repo`), `rust-gon-api` (14), and `rust-gon-worker` (2).
- **Lint & Format (`rtk make lint`):** `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings` passed with 0 warnings.
- **Compose Config (`docker compose config -q`):** Validated both `dev` (`.env.dev.example`) and `prod` (`.env.prod.example`) with `SHORT_CODE_SECRET`.
- **Live Smoke Test (`http://localhost:80`):** 3 consecutive `POST /urls` calls produced unpredictable 7-character codes (`y3kSlSM`, `LRllv4i`, `xuqr7Cz`), all redirecting with `302 Found`.
