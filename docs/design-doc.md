# Design Doc: Hệ thống rút gọn URL

**Tác giả:** _(tên bạn)_ · **Trạng thái:** Draft · **Cập nhật:** 14/12/2026

## 1. Bối cảnh và mục tiêu

Xây dựng dịch vụ rút gọn URL để củng cố kiến thức system design. Mục tiêu học tập: ước lượng quy mô, sinh ID phân tán, caching, partitioning, rate limiting, xử lý bất đồng bộ. Mỗi công nghệ thêm vào phải có lý do đo được.

**Ngoài phạm vi (giai đoạn đầu):** quản lý tổ chức/phân quyền, thanh toán, phát hiện link độc hại bằng ML.

## 2. Yêu cầu

**Chức năng**

- Tạo link rút gọn từ URL dài, có tùy chọn custom alias và thời hạn.
- Redirect từ short code sang URL gốc.
- Thống kê lượt click (bất đồng bộ).

**Phi chức năng (số đo được)**

- Redirect p99 < 20 ms khi cache hit _(measured Phase 3 prod via Nginx LB -> 2 replicas, 20 VUs, 15s: **4.20 ms**, ~16,089 req/s, 100% checks passed)_.
- Cache hit ratio > 90% _(measured Phase 2 k6: **99.99%** — 180,833 hits + 9,569 negative hits / 4 misses, 0 Redis errors)_.
- Sẵn sàng 99.9%; chấp nhận eventual consistency cho analytics.
- Không va chạm short code.

## 3. Ước lượng quy mô _(điều chỉnh theo giả định của bạn)_

| Chỉ số        | Giả định            | Kết quả                         |
| ------------- | ------------------- | ------------------------------- |
| Link tạo mới  | 100 triệu/tháng     | \~40 ghi/giây                   |
| Tỉ lệ đọc:ghi | 100:1               | \~4.000 redirect/giây (đỉnh x3) |
| Lưu trữ 5 năm | 6 tỉ link × \~500 B | \~3 TB                          |
| Độ dài mã     | Base62, 7 ký tự     | 62^7 ≈ 3,5 nghìn tỉ tổ hợp      |

## 4. Kiến trúc tổng quan

Modular monolith cho phần core (tạo + redirect), chia module rõ ràng; một worker riêng xử lý analytics.

`Client → Nginx (LB, rate limit) → App (N instance, stateless) → Redis (cache) → PostgreSQL (primary + read replica)`

`App → Queue (RabbitMQ) → Analytics worker → ClickHouse`

Tách read path và write path thành hai service chỉ khi load test cho thấy cần scale riêng.

**Công nghệ:** Rust (Axum trên Tokio), sqlx + PostgreSQL, Redis, Nginx. Cargo workspace gồm `core` (domain, trait `UrlRepository`), `api`, `worker`, `infra`; đổi DB sau này chỉ cần thêm một bản cài đặt trait ở `infra`.

**Rate Limiting & Multi-Instance Nginx (Phase 3 Spec):**
- **App-level Rate Limiter (`POST /urls`):** Self-written **Token Bucket** in `rust-gon-core` (injectable `Clock` trait for `FakeClock` TDD) backed by an atomic **Redis Lua** store in `rust-gon-infra` shared across all API instances. Env vars: `RATE_LIMIT_RPS=10`, `RATE_LIMIT_BURST=20`. Client key extracted from `X-Real-IP` (set by Nginx from `$remote_addr`, fallback to peer socket IP). Exceeding the limit returns `429 Too Many Requests` with a `Retry-After` header. On Redis errors, fail-open (allow request, log warning, increment `rate_limit_requests_total{decision="error"}`).
- **Edge Rate Limit (`GET /{code}`):** Protected at Nginx via `limit_req_zone` to avoid adding Redis write latency on the redirect hot path.
- **Multi-Instance Topology & Hardening:** Run 2+ stateless `api` replicas behind Nginx (`resolver 127.0.0.11` for Docker DNS upstream discovery; no fixed host port on `api` when scaled). Block public `/metrics` at Nginx (`location = /metrics { deny all; }` -> `403`) while Prometheus scrapes all `api` replicas internally via `dns_sd_configs`.

**Async Analytics Pipeline (Phase 4 Spec):**
- **ClickEvent Schema:** `{ event_id: Uuid, short_code: String, clicked_at: DateTime<Utc>, ip_hash: Option<String>, user_agent: Option<String>, referer: Option<String> }`. Client IP from `X-Real-IP` is hashed via `SHA-256(ip + ANALYTICS_IP_SALT)` to avoid storing raw PII.
- **Non-Blocking Publish (`rust-gon-api`):** Bounded `tokio::sync::mpsc` channel (`ANALYTICS_QUEUE_CAPACITY=10000`) drained by a background RabbitMQ publisher task. `GET /{code}` only calls `try_send` (zero network await on redirect); if the buffer is full or RabbitMQ is down, drop the event and increment `analytics_events_dropped_total` (fail-open).
- **RabbitMQ Topology & Worker (`rust-gon-worker`):** Durable direct exchange `rust_gon.events`, durable queue `click_events` (routing key `click.recorded`), and DLQ `click_events.dlq` for malformed JSON (`nack` without requeue). Worker batches up to `ANALYTICS_BATCH_SIZE=100` events or `ANALYTICS_FLUSH_INTERVAL_MS=1000`, inserts into ClickHouse over HTTP (`rustls`), and **only `ack`s** messages after ClickHouse confirms the batch write (per ADR #7); on ClickHouse errors, `nack` with requeue + backoff.
- **ClickHouse Schema & Stats Query:** Table `click_events` uses `MergeTree` (`PARTITION BY toYYYYMM(clicked_at)`, `ORDER BY (short_code, clicked_at)`). `GET /urls/{code}/stats` checks URL existence (returning `404` if missing) and queries ClickHouse for `{ short_code, total_clicks, last_clicked_at }` (`0` / `null` if no clicks yet; eventual consistency).

## 5. API

- `POST /urls` — body: `long_url`, `alias?`, `expires_at?` → `201` kèm `short_url`. Lỗi: `400` (URL không hợp lệ), `409` (alias trùng), `429` (rate limit).
- `GET /{code}` — `302` kèm `Location`; `404` nếu không tồn tại hoặc hết hạn.
- `GET /urls/{code}/stats` — `200` with `{ short_code, total_clicks, last_clicked_at }` (eventually consistent from ClickHouse); `404` if short code does not exist.

Dùng **302** để mọi lượt click đi qua server và đếm được (đổi lại tốn tải hơn 301).

## 6. Mô hình dữ liệu

- `urls(short_code text PK, long_url text, user_id uuid, created_at timestamptz, expires_at timestamptz)`: khóa chính `short_code` đảm bảo duy nhất và phục vụ truy vấn của đường redirect.
- Index `(user_id, created_at DESC)` khi cần liệt kê link theo người dùng, không cần bảng phụ.
- Hết hạn: lọc theo `expires_at` khi đọc, job định kỳ xóa theo lô các dòng quá hạn.
- Đọc redirect từ replica (chấp nhận trễ ngắn, có cache phía trước); đọc ngay sau khi tạo link thì đọc từ primary.
- Khi một primary không đủ: partition theo hash `short_code`, hoặc chuyển sang KV store sau trait `UrlRepository`.

## 7. Sinh short code

Giai đoạn đầu dùng sequence của PostgreSQL rồi mã hóa Base62, nên không va chạm giữa các instance. Khi cần tách khỏi một DB duy nhất, chuyển sang bộ sinh ID phân tán (Snowflake hoặc cấp dải ID qua Redis `INCRBY`). Custom alias dùng `INSERT ... ON CONFLICT DO NOTHING` trên khóa chính và trả `409` nếu trùng; mã sinh ra mà trùng alias có sẵn thì sinh lại. Cân nhắc xáo trộn ID để mã khó đoán.

- **Canonical Base62 convention:** A valid Base62 short code must match the exact canonical output produced by `encode` (`encode(decode(s)) == s`, length `7..=11`, no redundant leading zeros beyond 7 characters).
- **Custom alias separation:** Custom aliases do not pass through `base62::decode`; they are validated by a dedicated `validate_alias` function (allowed character set, length bounds, and reserved system paths).
- **Short Code Obfuscation (Anti-Enumeration):** Before `base62::encode`, sequential IDs from `url_id_seq` pass through a keyed 4-round balanced Feistel permutation (`IdObfuscator` in `rust-gon-core`) with cycle-walking over the 42-bit domain `[0, 62^7)` (`3,521,614,606,208` codes, ~3.52 trillion). The round PRF uses `SHA-256(key || round || half_be)` truncated to 21 bits. `SHORT_CODE_SECRET` is required at startup (fail-fast if missing or empty), and `id >= 62^7` returns an explicit `OutOfRange` error. Existing rows remain 100% compatible because lookups match `short_code` directly. See [ADR 0005](adr/0005-short-code-obfuscation.md).
- **Auth, Personal API Keys & Link Management:** Hybrid access model (`POST /urls` works anonymously with `user_id = NULL` or attaches `user_id` when authenticated). Web sessions use `Argon2id` passwords + 15-minute HS256 `rg_access` JWT cookie + 7-day rotating `rg_refresh` cookie (`HttpOnly; SameSite=Lax`, reuse detection revokes all sessions). Programmatic clients use `Authorization: Bearer rg_...` API keys (SHA-256 hash stored, plaintext shown once). `GET /urls` uses cursor pagination over `(user_id, created_at DESC)`; `DELETE /urls/{code}` hard-deletes owner links and invalidates Redis cache immediately (`204`, or `404` if not found/not owned). Reserved aliases include `"auth"` and `"api-keys"`. See [ADR 0006](adr/0006-auth-api-keys-link-management.md).

## 8. Caching

Cache-aside bằng Redis, TTL, eviction LRU. Có negative caching cho code không tồn tại (chống cache penetration) và cơ chế chống stampede (single-flight/lock) cho link nóng.

- **TTL & Invalidation (Phase 2):** `CACHE_TTL_SECS=3600` (clamp `min(TTL, expires_at - now)`), `NEGATIVE_CACHE_TTL_SECS=60`. When `POST /urls` creates a new URL or custom alias, delete/warm up that key in Redis immediately so negative cache entries do not block newly created aliases.
- **Stampede Protection (Phase 2 & 3):** In-process `SingleFlight` coalescing by `short_code` via `tokio` (`Drop` guard for cancellation safety). Retained in Phase 3 for 2–3 API instances (worst-case 2–3 DB queries on hot-key miss is negligible and avoids distributed lock latency/complexity; revisit only at higher replica counts).
- **Resilience:** Fail-open on Redis errors/timeouts (log warning, increment error metric, and fall back directly to PostgreSQL to preserve 99.9% availability).

## 9. Quyết định chính (ADR rút gọn)

| #   | Quyết định                   | Lý do                                                       | Đánh đổi                                                                                                     |
| --- | ---------------------------- | ----------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------ |
| 1   | Modular monolith             | Chức năng nhỏ, làm một mình                                 | Scale từng phần kém linh hoạt hơn                                                                            |
| 2   | HTTP 302                     | Đếm được click                                              | Tải server cao hơn                                                                                           |
| 3   | PostgreSQL                   | Ràng buộc duy nhất, transaction, nhẹ RAM, đủ cho quy mô đầu | Một primary chạm trần ghi; scale ngang phải tự chia shard hoặc đổi DB                                        |
| 4   | Sequence PostgreSQL + Base62 | Không va chạm, đơn giản                                     | Phụ thuộc một primary; đổi sang ID phân tán khi cần                                                          |
| 5   | Analytics qua queue          | Không làm chậm redirect                                     | Dữ liệu trễ (eventual)                                                                                       |
| 6   | Rust (Axum, sqlx)            | Độ trễ ổn định, type system chặt, có AI Agent hỗ trợ viết   | Compile lâu, đường cong học dốc                                                                              |
| 7   | RabbitMQ cho queue           | Nhẹ RAM, ack từng message, crate lapin thuần Rust           | Không replay: ghi click thô vào kho analytics trước khi ack; chuyển Kafka khi cần replay hoặc nhiều consumer |

## 10. Rủi ro và câu hỏi mở

- Link viral dồn tải vào một dòng dữ liệu → cache Redis + local cache phía trước.
- Xóa link hết hạn làm bảng phình (bloat) → xóa theo lô, theo dõi autovacuum.
- Một primary là điểm nghẽn ghi và điểm lỗi đơn → read replica, failover; đổi DB nếu load test chạm trần.
- SSRF/open redirect → validate URL, chặn địa chỉ nội bộ.
- Code Rust do AI Agent sinh → tự review base62, rate limiter, cache; không cho agent sửa test khi chưa được đồng ý.

## 11. Kiểm chứng và lộ trình

TDD cho base62, bộ sinh ID, rate limiter, validate URL; integration test với Postgres/Redis thật (Testcontainers); load test k6 đối chiếu các số ở mục 2.

1. Monolith Rust + PostgreSQL + Docker Compose.
2. Redis cache + Prometheus/Grafana, đo hit ratio.
3. Nhiều instance sau Nginx + rate limit.
4. Queue + analytics worker (+ ClickHouse).
5. Tùy chọn: cài thêm ScyllaDB sau trait UrlRepository, so sánh với Postgres, ghi kết quả vào ADR.

## 12. Quy trình phát triển (SDD + TDD)

Dự án phát triển theo SDD kết hợp TDD: doc này là spec và là nguồn sự thật, TDD áp dụng cho logic cốt lõi.

**Quy tắc cho AI Agent**

- Đọc mục spec liên quan trước khi viết code; không tự quyết định kiến trúc, công nghệ hay schema khác với doc.
- Muốn lệch khỏi spec thì đề xuất sửa doc hoặc thêm dòng ADR ở mục 9 và chờ đồng ý, không tự làm.
- Viết test từ spec trước, rồi viết code đến khi test pass.
- Không sửa hay xóa test để cho pass; chỉ sửa test khi người dùng đồng ý.
- Số đo thực tế khác dự kiến (load test) thì cập nhật mục 2 và 3, không giữ số cũ.
- **Ngôn ngữ (bắt buộc):** Luôn viết toàn bộ tài liệu (`docs/`, `README.md`, `CLAUDE.md`, `AGENTS.md`, ADR, plan), code, docstring, chú thích (comment), thông báo lỗi và commit message bằng **tiếng Anh**. (Trao đổi trong chat vẫn theo ngôn ngữ của người dùng).

**Tiêu chuẩn Clean Code (bắt buộc)**

- **Ranh giới lớp rõ ràng:** mọi quy tắc nghiệp vụ và validation (URL, alias, thời hạn `expires_at`, Base62) nằm trong `rust-gon-core`; HTTP handler trong `rust-gon-api` chỉ nhận request, gọi domain/repository và ánh xạ response.
- **Hàm ngắn, một trách nhiệm:** tách helper khi có truy vấn/logic lặp lại (DRY); không để handler dài hay lặp boilerplate dựng response lỗi — gom ánh xạ lỗi HTTP qua một kiểu `ApiError` (`IntoResponse`).
- **Kiểu lỗi chính xác theo ngữ cảnh:** tách lỗi read và write khi tập lỗi khác nhau, không để nhánh chết (unreachable error variant) ở nơi gọi; không dùng `unwrap()` / `expect()` trong luồng xử lý request production.
- **Cấu hình tường minh:** đọc biến môi trường qua struct `Config::from_env()` có giá trị mặc định rõ ràng, không hardcode địa chỉ bind hay kích thước pool rải rác trong `main.rs`.
- **Kiểm chứng sạch:** mọi thay đổi phải pass `make test` và `make lint` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`) với 0 cảnh báo.

**Công cụ bắt buộc cho agent**

- GitNexus: trước khi sửa code, dùng GitNexus (đồ thị tri thức của repo, qua MCP) để xem phụ thuộc và phạm vi ảnh hưởng; chạy lại gitnexus analyze khi index cũ. Thư mục index .gitnexus/ đưa vào .gitignore.
- RTK (Rust Token Killer): chạy các lệnh shell có output dài (cargo test, cargo build, git diff, docker compose logs) qua rtk để rút gọn output và tiết kiệm token.
- Ponytail: trước khi viết code, tự hỏi có cần viết không và repo hoặc thư viện chuẩn đã có chưa; chạy /ponytail-review trên diff trước khi báo hoàn thành. Ngoại lệ: các phần cốt lõi được chủ ý tự viết để học (base62, bộ sinh ID, rate limiter, cache-aside) không được thay bằng thư viện có sẵn.
- Nếu công cụ xung đột với doc này (ví dụ GitNexus tự tạo hoặc ghi đè CLAUDE.md), doc này thắng; người dùng review thay đổi đó trước khi commit.

**Superpowers**

Dùng các skill: `test-driven-development`, `writing-plans`, `executing-plans`, `requesting-code-review`, `verification-before-completion`, `systematic-debugging`. Dùng `brainstorming` chỉ cho tính năng mới ngoài phạm vi doc này.

- Design, plan hoặc ADR do skill tạo ra phải lưu trong `docs/` (`docs/adr/`, `docs/plans/`), không tạo tài liệu song song. Doc này luôn là nguồn sự thật; không lệch khỏi doc khi chưa được đồng ý.
- Giai đoạn đầu dùng `executing-plans`, không dùng `subagent-driven-development`. Sau khi viết test, agent dừng để người dùng review test rồi mới viết code.
- Không báo hoàn thành khi chưa chạy `make test` và `make lint` và dẫn kết quả thật.
- Ponytail vẫn áp dụng, trừ các phần cốt lõi được chủ ý tự viết (mục "Công cụ bắt buộc").

**Phạm vi áp dụng**

| Loại                       | Áp dụng cho                                                 | Cách làm                                                                                                                                                                                                     |
| -------------------------- | ----------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| SDD (spec trước)           | Kiến trúc, API, schema, số phi chức năng                    | Design doc, ADR, OpenAPI, migration SQL                                                                                                                                                                      |
| TDD (test trước, bắt buộc) | Base62, bộ sinh ID, rate limiter, validate URL, cache-aside | `cargo test`; `proptest` cho base62 (encode rồi decode ra ID gốc); đồng hồ giả cho rate limiter; ca biên URL: scheme lạ, quá dài, localhost, địa chỉ nội bộ (SSRF); cache: hit, miss, negative cache, lỗi DB |
| Integration test           | Repository, alias trùng, hết hạn, queue                     | Real Postgres, Redis, RabbitMQ via `docker compose` in `make test` (or Testcontainers on host with Docker socket), no mocks                                                                                  |
| Load test                  | Các số ở mục 2                                              | k6 trên đường redirect, so trước và sau khi thêm cache                                                                                                                                                       |
| Không cần TDD              | Handler HTTP mỏng, Dockerfile, wiring                       | Integration test là đủ                                                                                                                                                                                       |

**Vòng làm việc cho mỗi đơn vị**

1. Đọc mục spec liên quan.
2. Viết test từ spec; người dùng review test.
3. Agent viết code đến khi test pass.
4. Người dùng review code ở các phần cốt lõi.
5. Cập nhật spec hoặc ADR nếu có quyết định hay số đo mới.

## 13. Cấu trúc thư mục (monorepo)

Repo là monorepo gồm hai hệ độc lập: Cargo workspace cho backend, npm cho frontend; spec nằm trong `docs/` để agent và người cùng đọc.

```text
url-shortener/
├── CLAUDE.md                 # hướng dẫn cho agent: tóm tắt mục 12, trỏ tới docs/
├── README.md
├── makefile                  # lệnh chung: test, lint, up, loadtest
├── docker-compose.yml        # phần chung: service, network, volume
├── docker-compose.dev.yml    # ghi đè cho dev: mount source, hot-reload, mở cổng
├── docker-compose.prod.yml   # ghi đè cho prod: image đã build, restart, giới hạn tài nguyên
├── .env.example
├── .env.dev.example
├── .env.prod.example
├── .gitignore
├── docs/
│   ├── design.md             # bản design doc này
│   ├── adr/                  # mỗi quyết định một file ngắn
│   └── api/openapi.yaml      # hợp đồng API, dùng chung backend và web
├── backend/
│   ├── Cargo.toml            # workspace
│   ├── Cargo.lock            # commit vào git
│   ├── migrations/           # SQL migration (sqlx)
│   └── crates/
│       ├── core/             # ShortCode, base62, bộ sinh ID, trait UrlRepository / Cache / EventPublisher
│       ├── api/              # Axum: handler, middleware rate limit
│       ├── worker/           # consumer RabbitMQ xử lý analytics
│       └── infra/            # Postgres (sqlx), Redis, RabbitMQ
├── web/
│   ├── package.json
│   └── src/                  # frontend
├── deploy/
│   ├── docker/               # Dockerfile cho api, worker, web
│   ├── nginx/nginx.conf
│   └── observability/        # Prometheus, Grafana
├── loadtest/                 # script k6
└── .github/workflows/        # CI chạy theo từng thư mục
```

- **Test:** unit test và property test nằm trong từng crate; integration test (Testcontainers) nằm ở `backend/crates/<crate>/tests/`. Logic thuần trong `core` không phụ thuộc hạ tầng.
- **Hợp đồng API:** `docs/api/openapi.yaml` là nguồn sự thật; web sinh kiểu TypeScript từ file này thay vì viết tay.
- **Công cụ monorepo:** không cần Nx hay Turborepo; `makefile` ở gốc nối `cargo` và `npm`, CI dùng path filter để chỉ chạy phần có thay đổi.
- **Frontend:** đề xuất Vite + React + TypeScript (chưa chốt); trang quản lý link là SPA nên không cần SSR.
- **Đường dẫn:** `GET /{code}` chiếm đường dẫn gốc cho redirect, nên frontend phục vụ ở subdomain riêng hoặc dưới `/app`.

## 14. Quy ước dự án rust-gon

Tên dự án là `rust-gon`, dùng cho thư mục repo, tên image và tên service. Tên package của crate dùng tiền tố `rust-gon-`: `rust-gon-core`, `rust-gon-api`, `rust-gon-worker`, `rust-gon-infra`. Thư mục vẫn là `crates/core`, `crates/api`, v.v. Không đặt tên package là `core` vì trùng crate chuẩn của Rust.

**Lệnh: luôn dùng Makefile**

- Agent không gõ lệnh dài mà chạy qua `make <target>`. Thiếu target thì thêm vào `Makefile` trước rồi mới dùng.
- Biến `ENV` chọn môi trường, mặc định là `dev`: `make up`, `make up ENV=prod`.

| Target                  | Việc làm                                    |
| ----------------------- | ------------------------------------------- |
| `make up` / `make down` | Bật / tắt toàn bộ stack bằng Docker Compose |
| `make dev`              | Chạy backend với hot-reload                 |
| `make logs`             | Xem log của service                         |
| `make test`             | Chạy unit, property và integration test     |
| `make lint`             | `cargo fmt --check` và `cargo clippy`       |
| `make migrate`          | Chạy SQL migration                          |
| `make build`            | Build image                                 |
| `make loadtest`         | Chạy k6 trên đường redirect                 |

**Môi trường dev và prod**

- Hai file env: `.env.dev` và `.env.prod`. Makefile truyền `--env-file .env.$(ENV)` cho Compose.
- Chỉ commit `.env.dev.example` và `.env.prod.example`. `.env.dev` và `.env.prod` nằm trong `.gitignore`. Secret prod không commit và agent không được đọc.
- Compose gồm `docker-compose.yml` (phần chung), `docker-compose.dev.yml` (mount source, hot-reload, mở cổng debug) và `docker-compose.prod.yml` (image đã build, không mount source, restart policy, giới hạn tài nguyên).
- Log level: `debug` ở dev, `info` ở prod.

**Biến môi trường**

Quy tắc: giá trị thay đổi theo môi trường hoặc là secret thì đặt trong `.env.*`; phần nối dây cố định giữa các service đặt trong file Compose.

| Loại biến                  | Đặt ở                             | Ví dụ                                                     |
| -------------------------- | --------------------------------- | --------------------------------------------------------- |
| Secret                     | `.env.dev`, `.env.prod`           | `POSTGRES_PASSWORD`, `RABBITMQ_DEFAULT_PASS`              |
| Khác nhau giữa dev và prod | `.env.dev`, `.env.prod`           | tag image, `RUST_LOG`, cổng mở ra máy host, `APP_VERSION` |
| Cố định, không bí mật      | `environment:` trong file Compose | hostname `postgres`, `redis`, cổng nội bộ, tên DB         |

- Mỗi service chỉ nhận biến nó cần: dùng `environment:` liệt kê từng biến bằng nội suy `${...}`, không dùng `env_file:` cho cả file.
- Mỗi giá trị chỉ khai báo một lần. Không lặp mật khẩu ở cả `POSTGRES_PASSWORD` và `DATABASE_URL` trong env; dựng URL trong Compose:

```yaml
api:
  environment:
    DATABASE_URL: postgres://${POSTGRES_USER}:${POSTGRES_PASSWORD}@postgres:5432/${POSTGRES_DB}
    REDIS_URL: redis://redis:6379
    RUST_LOG: ${RUST_LOG:-info}
```

- Biến bắt buộc dùng `${VAR:?}` để thiếu giá trị thì lệnh báo lỗi ngay, không chạy với giá trị rỗng.
- Mật khẩu trong `DATABASE_URL` phải mã hóa URL nếu có ký tự đặc biệt (`@`, `/`, `:`); hoặc chọn mật khẩu chỉ gồm chữ và số.
- sqlx kiểm tra SQL lúc compile và chạy trên máy host, nên ở dev `DATABASE_URL` dùng `localhost` kèm cổng đã mở trong `docker-compose.dev.yml`. Hoặc dùng chế độ offline (`cargo sqlx prepare`) và commit thư mục `.sqlx/` để CI không cần DB.
- Thứ tự ưu tiên: biến shell đè file `.env`; `environment:` đè `env_file:`. Khi một biến có giá trị lạ, chạy `docker compose config` với đúng các cờ của `make` để xem giá trị cuối cùng.
- Chỉ commit `.env.dev.example` và `.env.prod.example`. `.env.prod` tạm đủ cho dự án học tập; nếu triển khai thật thì chuyển secret sang Docker secrets hoặc secret manager.

**Hot-reload (dev)**

- Backend: `cargo watch -x run` (hoặc `bacon`), chạy qua `make dev`.
- Trong container dev, mount source và dùng volume riêng cho `target/` và cache cargo để build lại nhanh.
- Frontend: dùng HMR có sẵn của Vite.

**Docker image**

- Dùng biến thể `-alpine` cho từng stack khi có: `rust` (build), `node` (build web), `postgres`, `redis`, `rabbitmq` (`-management-alpine`), `nginx`.
- Ghim tag phiên bản cụ thể, không dùng `latest`. Khai báo phiên bản ở một chỗ (biến trong `.env.*` hoặc `ARG`); nâng phiên bản thì chỉ sửa chỗ đó rồi chạy lại `make test`.
- Rust: build đa tầng trên `rust:<phiên bản>-alpine` (cần `musl-dev`), cache dependency bằng `cargo-chef`, image chạy cuối là `alpine`. Dùng `rustls` thay OpenSSL cho sqlx, lapin và redis.
- Postgres: ghim major version. Nâng major cần dump/restore hoặc `pg_upgrade`. Không đổi qua lại giữa alpine và Debian khi đã có dữ liệu (collation khác nhau).
- Stack nào không có biến thể alpine chính thức thì dùng bản mặc định và ghi lý do vào ADR.

## 15. Quy ước Git và PR

**Nguyên tắc chung**

- `main` được bảo vệ bằng ruleset: mọi thay đổi (kể cả của agent) đi qua PR, CI (`make lint`, `make test`) phải xanh, merge bằng squash.
- Agent làm việc trên nhánh riêng, mở PR vào `main`, không push trực tiếp và không tự merge.
- Mỗi PR một mục đích, nhỏ đủ để review (một task trong plan, một module hoặc một ADR).

**Đặt tên nhánh**

Dạng `<loại>/<phạm-vi>-<mô-tả-ngắn>`, chữ thường, gạch ngang, tiếng Anh không dấu.

| Loại       | Dùng cho                        | Ví dụ                       |
| ---------- | ------------------------------- | --------------------------- |
| `feat`     | Tính năng mới                   | `feat/core-base62`          |
| `fix`      | Sửa lỗi                         | `fix/api-redirect-404`      |
| `test`     | Chỉ thêm hoặc sửa test          | `test/core-id-generator`    |
| `docs`     | Doc, ADR, plan, OpenAPI         | `docs/plan-giai-doan-2`     |
| `refactor` | Đổi cấu trúc, không đổi hành vi | `refactor/infra-repository` |
| `chore`    | Cấu hình, CI, Docker, Makefile  | `chore/compose-split`       |

Phạm vi lấy theo crate hoặc thư mục: `core`, `api`, `worker`, `infra`, `web`, `deploy`, `docs`.

**Mẫu commit (Conventional Commits)**

```text
<loại>(<phạm vi>): <mô tả ngắn, thể mệnh lệnh, tối đa ~72 ký tự>

<thân commit, tùy chọn: vì sao đổi, không lặp lại diff>

Refs: docs/design.md mục <số> | docs/plans/<file>.md task <số>
```

Ví dụ: `feat(core): reject non-canonical base62 codes`.

- Mỗi commit biên dịch được và test qua; tách commit test và commit code khi hữu ích (thể hiện test trước, code sau).
- Không commit secret, `.env.dev`, `.env.prod`, thư mục `target/`, `.gitnexus/`.
- Commit plan đã duyệt riêng, trước khi code: `docs(plan): giai đoạn 2`.
- Đổi lệch spec thì sửa doc hoặc thêm ADR trong cùng PR, ghi rõ ở phần mô tả.

**Mẫu mô tả PR**

```markdown
## Mục đích

<Một hai câu: làm gì và vì sao.>

## Spec / Plan

- Doc: docs/design.md mục <số>
- Plan: docs/plans/<file>.md task <số> (nếu có)
- ADR: <liên kết hoặc "không">

## Thay đổi chính

- <crate / file>: <thay đổi>

## Kiểm chứng

- [ ] Test viết trước, đã được duyệt
- [ ] `make lint` và `make test` đạt
- [ ] Số đo liên quan (nếu có): <p99, hit ratio...>

## Lệch spec

<Không có | mô tả chỗ lệch và doc/ADR đã cập nhật>

## Lưu ý cho người review

<Phần cốt lõi cần đọc kỹ, rủi ro, việc làm tiếp theo.>
```

**Merge**

- Chỉ squash merge; tiêu đề commit squash theo mẫu commit ở trên, thân commit lấy từ mục "Mục đích".
- Xóa nhánh sau khi merge.
- PR đổi spec hoặc kiến trúc (doc, ADR) nên tách khỏi PR code khi có thể.
