ENV ?= dev
COMPOSE = docker compose --env-file .env.$(ENV) -f docker-compose.yml -f docker-compose.$(ENV).yml

.PHONY: help up down dev logs test lint migrate build loadtest config

help: ## Hiển thị danh sách lệnh hỗ trợ
	@echo "Các lệnh khả dụng (mặc định ENV=dev):"
	@echo "  make up [ENV=dev|prod]       Bật toàn bộ stack bằng Docker Compose"
	@echo "  make down [ENV=dev|prod]     Tắt toàn bộ stack"
	@echo "  make dev                     Chạy backend với hot-reload (cargo-watch)"
	@echo "  make logs [ENV=dev|prod]     Xem log của các service"
	@echo "  make test                    Chạy unit, property và integration test"
	@echo "  make lint                    Chạy cargo fmt --check và cargo clippy"
	@echo "  make migrate                 Chạy SQL migration (sqlx)"
	@echo "  make build [ENV=dev|prod]    Build Docker image"
	@echo "  make loadtest                Chạy k6 trên đường redirect"
	@echo "  make config [ENV=dev|prod]   Kiểm tra cấu hình docker compose cuối cùng"

up: ## Bật toàn bộ stack bằng Docker Compose
	$(COMPOSE) up -d

down: ## Tắt toàn bộ stack
	$(COMPOSE) down

dev: ## Chạy backend với hot-reload
	$(COMPOSE) up api worker

logs: ## Xem log của service
	$(COMPOSE) logs -f

test: ## Chạy unit, property và integration test
	$(COMPOSE) up -d --wait postgres
	$(COMPOSE) run --rm --no-deps api cargo test --workspace

lint: ## Chạy cargo fmt --check và cargo clippy
	$(COMPOSE) run --rm --no-deps api sh -c "cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings"

migrate: ## Chạy SQL migration
	$(COMPOSE) up -d --wait postgres
	$(COMPOSE) run --rm --no-deps api cargo run -p rust-gon-api -- --migrate-only

build: ## Build Docker image
	$(COMPOSE) build

loadtest: ## Chạy k6 trên đường redirect
	$(COMPOSE) --profile loadtest run --rm k6 run /scripts/redirect.js

config: ## Kiểm tra cấu hình Compose cuối cùng
	$(COMPOSE) config
