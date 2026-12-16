# Implementation Plan: Keyed 4-Round Feistel Short Code Obfuscation

- **Branch:** `feat/core-feistel-short-code`
- **Spec:** `docs/design-doc.md` (Section 7), `docs/adr/0005-short-code-obfuscation.md`
- **Constraints:** Zero new crates (reuse `sha2`), zero DB migrations, fail-fast on missing/empty `SHORT_CODE_SECRET`, strict `OutOfRange` for `id >= 62^7`, English-only docs/code/comments/errors.

---

### Task 1: Pure `IdObfuscator` (`rust-gon-core`) — TDD First
**Dependencies:** None.
**Files:**
- Create: `backend/crates/core/src/id_obfuscator.rs`
- Modify: `backend/crates/core/src/lib.rs` (export `pub mod id_obfuscator;`)

**Tests First (Stop for user review before implementation if required by workflow):**
- Rejects empty/whitespace secret (`ObfuscatorError::EmptySecret`).
- Rejects `id >= 62^7` (`ObfuscatorError::OutOfRange`).
- `proptest`: `deobfuscate(obfuscate(id)) == Ok(id)` across `[0, 62^7)`.
- Bijection / zero collisions across `0..10_000` consecutive IDs.
- Non-predictability: consecutive IDs (`1, 2, 3`) produce distinct, non-sequential 7-char codes without `000000` prefix.
- Key sensitivity: different secrets map the same ID to different outputs.

**Verification:** `rtk make test`, `rtk make lint`.

---

### Task 2: Inject `IdObfuscator` into `PostgresUrlRepository` (`rust-gon-infra`)
**Dependencies:** Task 1.
**Files:**
- Modify: `backend/crates/infra/src/postgres.rs` (store `IdObfuscator` in `PostgresUrlRepository`; apply `obfuscator.obfuscate(next_id as u64)` before `base62::encode`)
- Modify: `backend/crates/infra/tests/postgres_url_repo.rs` (verify generated codes are 7-char non-sequential canonical Base62 and still retry cleanly on custom-alias collision)

**Verification:** `rtk make test`, `rtk make lint`.

---

### Task 3: Wire `SHORT_CODE_SECRET` in API, Compose, Env & CI
**Dependencies:** Task 2.
**Files:**
- Modify: `backend/crates/api/src/main.rs` (`Config::from_env()` requires non-empty `SHORT_CODE_SECRET`, fail-fast if missing/blank; pass `IdObfuscator` to `PostgresUrlRepository`)
- Modify: `backend/crates/api/tests/http_api.rs` (pass test `IdObfuscator` to `PostgresUrlRepository`)
- Modify: `.env.dev.example`, `.env.prod.example`, `.env.dev`, `docker-compose.yml`, `.github/workflows/backend.yml` (add `SHORT_CODE_SECRET`)
- Modify: `docs/adr/0005-short-code-obfuscation.md` (mark `Accepted` and record verified test results)

**Verification:** `rtk make config` (dev & prod), `rtk make fmt`, `rtk make lint`, `rtk make test`.
