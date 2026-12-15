# CLAUDE.md

Instructions for AI Agents working on **rust-gon**.

## Source of Truth

- Read [docs/design-doc.md](docs/design-doc.md) before writing or modifying any code.
- Do not change architecture, technology choices, or database schemas on your own.
- To deviate from the spec, propose an update to `docs/design-doc.md` or add an ADR in `docs/adr/` and wait for user approval.

## Language (Mandatory)

- Always write all documentation (`docs/`, `README.md`, `CLAUDE.md`, `AGENTS.md`, ADRs, plans), code, docstrings, inline comments, error messages, and commit messages in **English**.
- Chat replies follow the user's language.

## Development Workflow (SDD + TDD)

1. **Read the relevant spec section** in `docs/design-doc.md` and `docs/api/openapi.yaml`.
2. **Write tests from the spec first** (mandatory TDD for `base62`, ID generator, `rate limiter`, `validate_url`, `cache-aside`). Stop for user review before writing production code.
3. **Write minimal code until tests pass.** Never edit or delete tests just to make them pass without user approval.
4. **User reviews core code.**
5. **Update the spec or ADRs** if new decisions or benchmarks (e.g., k6 load test results) emerge.

### Testing Scope
- **Unit & Property Tests (`core`):** `cargo test`, `proptest` for `base62`, fake clock for `rate limiter`, SSRF edge cases for `validate_url`, and cache states (`hit`, `miss`, `negative cache`, DB error).
- **Integration Tests (`backend/crates/<crate>/tests/`):** Real Postgres, Redis, and RabbitMQ instances (no mocks).
- **Load Tests (`loadtest/`):** k6 against the redirect path (`GET /{code}`).

## Mandatory Tools

- **GitNexus:** Check dependencies and impact scope before editing code (`gitnexus analyze` when the index is stale). `.gitnexus/` is listed in `.gitignore`.
- **RTK (Rust Token Killer):** Wrap shell commands with long output (`cargo test`, `cargo build`, `make test`, `make lint`, `git diff`, `docker compose logs`) with `rtk` to save tokens.
- **Ponytail:** Before writing code, check whether the repo or standard library already provides it; run `/ponytail-review` on diffs before reporting completion. Exception: core modules intentionally written from scratch for learning (`base62`, ID generator, `rate limiter`, `cache-aside`) must not be replaced by external libraries.
- If any tool conflicts with `docs/design-doc.md`, **`docs/design-doc.md` wins**.

## Superpowers

- **Allowed skills:** `test-driven-development`, `writing-plans`, `executing-plans`, `requesting-code-review`, `verification-before-completion`, `systematic-debugging`.
- **`brainstorming`:** Only for new features outside the scope of `docs/design-doc.md`.
- **Document location:** Save all skill-generated designs, plans, and ADRs under `docs/` (`docs/adr/`, `docs/plans/`); do not create parallel docs.
- **Early-stage restriction:** Do not use `subagent-driven-development` (use `executing-plans` only). Stop after writing tests for user review before implementing.
- **Completion gate:** Only report completion after running `make test` and `make lint` and citing real results.

## Project Conventions

- Project name: `rust-gon`. Crate names: `rust-gon-core`, `rust-gon-api`, `rust-gon-worker`, `rust-gon-infra`.
- Always run commands via `Makefile` (`make up`, `make down`, `make dev`, `make logs`, `make test`, `make lint`, `make migrate`, `make build`, `make loadtest`). Add missing targets to `Makefile` first.
- Never read or commit `.env.dev` or `.env.prod`. Use `.env.dev.example` and `.env.prod.example` as templates.
- **Clean Code (Mandatory):**
  - Keep business rules and validation in `rust-gon-core`; keep handlers in `rust-gon-api` thin and map HTTP errors via `ApiError` (`IntoResponse`).
  - Avoid duplicated SQL/logic (extract private helpers), separate read/write error types to avoid unreachable branches, and never call `unwrap()` in request paths.
  - Load configuration centrally via `Config::from_env()`; always pass `make test` and `make lint` with zero warnings.
