ENV ?= dev
COMPOSE = docker compose --env-file .env.$(ENV) -f docker-compose.yml -f docker-compose.$(ENV).yml

.PHONY: help up down dev logs test lint fmt migrate build loadtest config observability-up observability-down web-dev web-test web-lint web-build

help: ## Show available targets
	@echo "Available targets (default ENV=dev):"
	@echo "  make up [ENV=dev|prod]               Start the full Docker Compose stack"
	@echo "  make down [ENV=dev|prod]             Stop the Docker Compose stack"
	@echo "  make dev                             Run backend services with hot-reload (cargo-watch)"
	@echo "  make logs [ENV=dev|prod]             Follow service logs"
	@echo "  make test                            Run unit, property, and integration tests"
	@echo "  make lint                            Run cargo fmt --check and cargo clippy"
	@echo "  make fmt                             Format Rust workspace with cargo fmt"
	@echo "  make migrate                         Run SQL migrations (sqlx)"
	@echo "  make build [ENV=dev|prod]            Build Docker images"
	@echo "  make loadtest                        Run k6 load test against redirect endpoint"
	@echo "  make config [ENV=dev|prod]           Render resolved Docker Compose configuration"
	@echo "  make observability-up [ENV=dev|prod] Start Prometheus and Grafana stack"
	@echo "  make observability-down [ENV=dev|prod] Stop Prometheus and Grafana stack"
	@echo "  make web-dev                         Run frontend Vite dev server on host (:5173) with HMR"
	@echo "  make web-test                        Run frontend unit tests (Vitest)"
	@echo "  make web-lint                        Run frontend TypeScript typecheck"
	@echo "  make web-build                       Build frontend production bundle"

up: ## Start the full Docker Compose stack
	$(COMPOSE) up -d

down: ## Stop the Docker Compose stack
	$(COMPOSE) down

dev: ## Run backend services with hot-reload
	$(COMPOSE) up api worker

logs: ## Follow service logs
	$(COMPOSE) logs -f

test: ## Run unit, property, and integration tests
	$(COMPOSE) up -d --wait postgres redis rabbitmq clickhouse
	$(COMPOSE) run --rm --no-deps api cargo test --workspace

lint: ## Run cargo fmt --check and cargo clippy
	$(COMPOSE) run --rm --no-deps api sh -c "cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings"

fmt: ## Format Rust workspace with cargo fmt
	$(COMPOSE) run --rm --no-deps api cargo fmt --all

migrate: ## Run SQL migrations
	$(COMPOSE) up -d --wait postgres
	$(COMPOSE) run --rm --no-deps api cargo run -p rust-gon-api -- --migrate-only

build: ## Build Docker images
	$(COMPOSE) build

loadtest: ## Run k6 load test against redirect endpoint
	$(COMPOSE) --profile loadtest run --rm k6 run /scripts/redirect.js

config: ## Render resolved Docker Compose configuration
	$(COMPOSE) config

observability-up: ## Start Prometheus and Grafana stack
	$(COMPOSE) --profile observability up -d

observability-down: ## Stop Prometheus and Grafana stack
	$(COMPOSE) --profile observability down

web-dev: ## Run frontend Vite dev server on host (:5173) with HMR
	cd web && npm run dev:host

web-test: ## Run frontend unit tests
	cd web && npm test

web-lint: ## Run frontend TypeScript typecheck
	cd web && npm run typecheck

web-build: ## Build frontend production bundle
	cd web && npm run build
