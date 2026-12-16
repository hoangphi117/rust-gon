# Feature Plan: QR Code Generation (`GET /urls/{code}/qr` + Web UI)

- **Branch:** `feat/api-web-qr-code`
- **Spec:** `docs/api/openapi.yaml` (`GET /urls/{code}/qr`)
- **Design:** Standard high-contrast QR (black modules on white quiet zone), supporting both `svg` and `png` formats (`size` `128..=1024`, default `256`), generated on-demand without storing images in DB.

## Tasks

1. **OpenAPI Spec (`docs/api/openapi.yaml`)**
   - Add `GET /urls/{code}/qr` with query parameters `format` (`svg` | `png`, default `svg`), `size` (`128..=1024`, default `256`), `download` (`boolean`, default `false`).
   - Document `200` (`image/svg+xml`, `image/png`, `Cache-Control: public, max-age=3600`), `400`, and `404`.

2. **Pure QR Generator (`rust-gon-core`) — TDD**
   - Add pure-Rust `qrcode` (SVG feature) and `png` crates to `backend/Cargo.toml` and `backend/crates/core/Cargo.toml`.
   - Create `backend/crates/core/src/qr.rs` with unit tests for SVG output, PNG header/dimensions, size bounds, and invalid format handling.

3. **HTTP Endpoint (`rust-gon-api`)**
   - Add `GET /urls/{code}/qr` in `backend/crates/api/src/lib.rs` (verifies link exists/active, renders QR for `{public_base_url}/{short_code}`, sets `Content-Type`, `Cache-Control`, and optional `Content-Disposition`).
   - Add integration tests in `backend/crates/api/tests/http_api.rs` for `200` SVG/PNG + `download=true`, `400` invalid params, and `404` unknown code.

4. **Frontend UI (`web/`)**
   - Regenerate `web/src/api/schema.d.ts` from `docs/api/openapi.yaml`.
   - Add `getQrCodeUrl` helper in `web/src/api/client.ts` + tests.
   - Display crisp QR preview + Download PNG / Download SVG buttons on the created link card and a QR modal trigger on each Recent Links item in `web/src/App.tsx`.

5. **Verification**
   - `rtk make fmt`, `rtk make lint`, `rtk make test`.
   - `make web-lint`, `make web-test`, `make web-build`.
   - Verify live `GET http://localhost/urls/{code}/qr?format=svg` and `?format=png` through Nginx.
