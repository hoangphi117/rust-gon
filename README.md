# rust-gon

Hệ thống rút gọn URL xây dựng bằng Rust (Axum, Tokio, sqlx), PostgreSQL, Redis, RabbitMQ và Nginx theo quy trình **SDD + TDD**.

## Tài liệu

- [Design Doc (Nguồn sự thật)](docs/design-doc.md)
- [OpenAPI Contract](docs/api/openapi.yaml)
- [Architecture Decision Records](docs/adr/README.md)
- [Hướng dẫn AI Agent](CLAUDE.md)

## Bắt đầu nhanh (Development)

1. Tạo file biến môi trường dev từ mẫu:
   ```bash
   cp .env.dev.example .env.dev
   ```
2. Khởi động stack:
   ```bash
   make up
   ```
3. Chạy backend ở chế độ hot-reload:
   ```bash
   make dev
   ```
4. Xem các lệnh hỗ trợ:
   ```bash
   make help
   ```
