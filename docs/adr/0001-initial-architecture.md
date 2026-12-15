# ADR 0001: Kiến trúc nền tảng giai đoạn đầu

- **Trạng thái:** Accepted
- **Ngày:** 2026-12-14
- **Tham chiếu:** [Design Doc — Mục 9](../design.md)

## Quyết định

1. **Modular monolith (Rust — Axum, sqlx)**: chia crate rõ ràng (`rust-gon-core`, `rust-gon-api`, `rust-gon-worker`, `rust-gon-infra`) trong một Cargo workspace; chỉ tách service khi load test chứng minh cần scale riêng.
2. **HTTP 302** cho redirect để mọi lượt click đi qua server và đếm được analytics.
3. **PostgreSQL** làm kho lưu trữ chính giai đoạn đầu (ràng buộc `UNIQUE`, transaction, nhẹ RAM); **Sequence + Base62 (7 ký tự)** để sinh short code không va chạm.
4. **Redis** làm cache-aside với TTL, LRU, negative caching và chống stampede.
5. **RabbitMQ (`lapin`)** cho hàng đợi sự kiện click bất đồng bộ tới `rust-gon-worker` (ghi ClickHouse); ghi click thô trước khi ack.
6. **Docker Alpine & `rustls`**: ưu tiên image `-alpine` ghim phiên bản cụ thể, dùng `rustls` thay OpenSSL.
