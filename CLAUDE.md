# CLAUDE.md

Hướng dẫn cho AI Agent làm việc trên dự án **rust-gon**.

## Nguồn sự thật (Source of Truth)

- Đọc [docs/design.md](docs/design.md) trước khi viết hoặc sửa bất kỳ code nào.
- Không tự ý quyết định kiến trúc, công nghệ hay schema khác với `docs/design.md`.
- Nếu cần lệch khỏi spec, đề xuất sửa `docs/design.md` hoặc thêm ADR trong `docs/adr/` và chờ người dùng đồng ý trước khi thực hiện.

## Quy trình phát triển (SDD + TDD)

1. **Đọc mục spec liên quan** trong `docs/design.md` và `docs/api/openapi.yaml`.
2. **Viết test từ spec trước** (TDD bắt buộc cho: `base62`, bộ sinh ID, `rate limiter`, `validate URL`, `cache-aside`). Chờ người dùng review test.
3. **Viết code đến khi test pass**. Không sửa hoặc xóa test để cho pass khi chưa được người dùng đồng ý.
4. **Người dùng review code** ở các phần cốt lõi.
5. **Cập nhật spec / ADR** nếu có quyết định hoặc số đo mới (ví dụ kết quả load test k6).

### Phạm vi kiểm thử
- **Unit & Property test (`core`)**: `cargo test`, `proptest` cho `base62`, đồng hồ giả cho `rate limiter`, ca biên SSRF cho `validate URL`, các trạng thái cache (`hit`, `miss`, `negative cache`, lỗi DB).
- **Integration test (`backend/crates/<crate>/tests/`)**: Testcontainers với Postgres, Redis, RabbitMQ thật (không mock).
- **Load test (`loadtest/`)**: k6 trên đường redirect (`GET /{code}`).

## Công cụ bắt buộc

- **GitNexus**: trước khi sửa code, kiểm tra phụ thuộc và phạm vi ảnh hưởng qua GitNexus (chạy lại `gitnexus analyze` khi index cũ). Thư mục `.gitnexus/` được ignore trong `.gitignore`.
- **RTK (Rust Token Killer)**: chạy các lệnh có output dài (`cargo test`, `cargo build`, `git diff`, `docker compose logs`) qua `rtk` để rút gọn output.
- **Ponytail**: trước khi viết code, tự kiểm tra xem có cần viết mới không hay repo/thư viện chuẩn đã có; chạy `/ponytail-review` trên diff trước khi báo hoàn thành. Ngoại lệ: các phần cốt lõi chủ ý tự viết để học (`base62`, bộ sinh ID, `rate limiter`, `cache-aside`) không thay bằng thư viện ngoài.
- Nếu công cụ xung đột với `docs/design.md`, **`docs/design.md` thắng**.

## Skills hỗ trợ (Superpowers)

Các skill tương thích từ `obra/superpowers` đã được cài sẵn ở thư mục global (`~/.gemini/config/skills/`):

- **Dùng mặc định:** `test-driven-development`, `verification-before-completion`, `systematic-debugging`, `requesting-code-review`, `receiving-code-review`, `executing-plans`, `writing-plans`.
- **Dùng có điều kiện (giữ nguyên spec trong `docs/design.md`):** `brainstorming` (chỉ cho phần chưa chốt/ADR mới), `subagent-driven-development`, `dispatching-parallel-agents`, `using-git-worktrees` (nhớ tạo `.env.dev` từ `.env.dev.example`), `finishing-a-development-branch`.
- **Không dùng:** `using-superpowers` (tránh ghi đè thứ tự ưu tiên của `docs/design.md`).

## Quy ước dự án

- Tên project: `rust-gon`. Tên crate: `rust-gon-core`, `rust-gon-api`, `rust-gon-worker`, `rust-gon-infra`.
- Luôn chạy lệnh qua `Makefile` (`make up`, `make down`, `make dev`, `make logs`, `make test`, `make lint`, `make migrate`, `make build`, `make loadtest`). Thiếu target thì bổ sung vào `Makefile` trước.
- Không đọc hoặc commit `.env.dev`, `.env.prod`. Chỉ dùng `.env.dev.example` và `.env.prod.example` làm mẫu.
- **Clean Code (bắt buộc):**
  - Rule nghiệp vụ & validation đặt trong `rust-gon-core`; handler trong `rust-gon-api` mỏng, ánh xạ lỗi qua `ApiError` (`IntoResponse`).
  - Không lặp SQL/logic (gom helper private), tách lỗi read/write tránh nhánh chết, không `unwrap()` trong request path.
  - Cấu hình đọc tập trung qua `Config::from_env()`; luôn pass `make test` và `make lint` với 0 cảnh báo.
