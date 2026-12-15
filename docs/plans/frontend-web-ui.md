# Phase 5 (Frontend): `rust-gon` Web UI (`Vite + React + TypeScript`)

- **Branch:** `feat/web-url-shortener-ui`
- **Source of Truth:** `docs/design-doc.md` (Sections 12, 13, 14), `docs/api/openapi.yaml`
- **Aesthetic Direction:** Dark Industrial / Precision Telemetry (`#0E1013` obsidian base, `#E85D2A` Rust Signal Orange accent, `Space Grotesk` + `IBM Plex Mono` + `IBM Plex Sans`)

## Tasks

1. **Tooling & OpenAPI Type Generation (`web/`)**
   - Add `openapi-typescript`, `vitest`, `jsdom`, `@testing-library/react`, `@testing-library/jest-dom` to `web/package.json`.
   - Configure `web/vite.config.ts` with `base: '/app/'` and Vitest `jsdom` environment.
   - Add `web/tsconfig.json`, `web/tsconfig.app.json`, `web/tsconfig.node.json`.
   - Generate `web/src/api/schema.d.ts` from `docs/api/openapi.yaml`.

2. **Typed API Client, Validation & Tests First (`web/src/`)**
   - Write unit tests (`web/src/api/client.test.ts`, `web/src/lib/ledger.test.ts`) covering:
     - `createShortUrl`: `201 Created`, `400 Bad Request`, `409 Conflict`, `429 Too Many Requests` (`Retry-After` parsing).
     - `getShortUrlStats`: `200 OK`, `404 Not Found`.
     - Local link ledger (`localStorage` save, deduplicate, remove, clear) and input helpers (extracting short code from `short_url`, RFC 3339 conversion).
   - Implement `web/src/api/client.ts`, `web/src/lib/ledger.ts`, and `web/src/lib/format.ts` until all tests pass.

3. **Industrial Telemetry UI (`web/src/`)**
   - Load `Space Grotesk`, `IBM Plex Sans`, and `IBM Plex Mono` in `web/index.html`.
   - Define CSS variable design system in `web/src/styles/tokens.css` and layout/animations in `web/src/styles/app.css`.
   - Build asymmetric 2-column workspace in `web/src/App.tsx`:
     - Left: Link Minting Station (`POST /urls`, optional `alias` & `expires_at`, 429 countdown, 1-click Copy result card).
     - Right: Live Click Telemetry (`GET /urls/{code}/stats` lookup + refresh + `localStorage` Recent Minted Ledger).

4. **Nginx `/app/` Routing, Docker, Makefile & CI**
   - Update `deploy/docker/Dockerfile.web` (add `dev` stage for Vite HMR + `runtime` stage serving `/usr/share/nginx/html/app`).
   - Update `deploy/nginx/nginx.conf` to route `/app` -> `/app/` and `/app/` -> `http://web:80` (with WebSocket upgrade for Vite HMR).
   - Add `web` service to `docker-compose.yml`, `docker-compose.dev.yml`, `docker-compose.prod.yml`.
   - Add `web-test` / `web-lint` / `web-build` to `Makefile` and `.github/workflows/frontend.yml`.

5. **Verification**
   - `npm run typecheck`, `npm test`, `npm run build` in `web/`.
   - `rtk make config` (dev & prod) + `rtk make up` -> verify `http://localhost/app/` serves the UI and end-to-end `POST /urls` -> `GET /{code}` -> `GET /urls/{code}/stats` works from Nginx.
