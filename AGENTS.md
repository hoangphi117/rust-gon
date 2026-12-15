# Workspace Rules: rust-gon

- **Source of Truth:** Read `docs/design-doc.md` before modifying code. If any tool or skill conflicts with `docs/design-doc.md`, `docs/design-doc.md` wins.
- **Language (Mandatory):** Always write all documentation (`docs/`, `README.md`, `CLAUDE.md`, `AGENTS.md`, ADRs, plans), code, docstrings, inline comments, error messages, and commit messages in **English**. Chat replies follow the user's language.
- **Allowed Superpowers:** `test-driven-development`, `writing-plans`, `executing-plans`, `requesting-code-review`, `verification-before-completion`, `systematic-debugging`. Use `brainstorming` only for new features outside the scope of `docs/design-doc.md`.
- **Forbidden in Early Stage:** Do not use `subagent-driven-development`; use `executing-plans` and stop after writing tests so the user can review them before implementation begins.
- **Skill-Generated Docs:** Save all designs, plans, and ADRs in `docs/` (`docs/adr/`, `docs/plans/`); do not create parallel documentation.
- **Mandatory Tools:** GitNexus (check dependencies and impact before editing), RTK (run commands with long output via `rtk`), Ponytail (except core learning modules intentionally written from scratch: `base62`, ID generator, `rate limiter`, `cache-aside`).
- **Verification & Clean Code:** Run all changes through `Makefile` (`make test`, `make lint`). Never report completion without real verification output.
