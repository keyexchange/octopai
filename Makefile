# OctopAI v1.1.0 — Build, Test & Run Targets
# Author: Prof Ash (ash@keyexchange.org)

VERSION := $(shell cat VERSION)
CONTAINER_RT ?= $(shell command -v podman 2>/dev/null || command -v docker 2>/dev/null)

.PHONY: help build build-rust build-web test test-rust test-rust-podman test-web lint fmt run image compose-up compose-down sync-brand clean

help:
	@echo "OctopAI v$(VERSION) targets:"
	@echo "  make build            Build Rust binaries and React Studio UI"
	@echo "  make build-rust       Build octopai-node and octopai-cli (release, locked)"
	@echo "  make build-web        Install/build web/ into web/dist"
	@echo "  make test             Run Rust workspace and web unit/integration tests"
	@echo "  make test-rust-podman Run cargo test --workspace --locked inside Podman (rust:1.88.0-alpine3.21)"
	@echo "  make lint             Run clippy, rustfmt check, TypeScript check, and Docs SPA syntax check"
	@echo "  make fmt              Format Rust workspace"
	@echo "  make run              Start octopai-node with config/local_mesh.toml"
	@echo "  make image            Build OCI container image octopai:$(VERSION) (Podman primary, Docker fallback)"
	@echo "  make compose-up       Start the multi-node compose stack"
	@echo "  make compose-down     Stop and remove the multi-node compose stack"
	@echo "  make sync-brand       Sync assets/brand into web/public/brand and docs/site/assets/brand"
	@echo "  make clean            Remove build outputs"

build: build-web build-rust

build-rust:
	cargo build --release --locked --bins

build-web:
	cd web && ([ -d node_modules ] || npm install --no-audit --no-fund) && npm run build

test: test-rust test-web

test-rust:
	cargo test --workspace

test-rust-podman:
	@command -v podman >/dev/null 2>&1 || { echo "Error: install Podman (https://podman.io/docs/installation)"; exit 1; }
	podman run --rm -v "$(CURDIR):/workspace" -w /workspace docker.io/library/rust:1.88.0-alpine3.21 \
		sh -c 'apk add --no-cache musl-dev gcc g++ make pkgconf && cargo test --workspace --locked'

test-web:
	cd web && npx vitest run --coverage

lint:
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets -- -D warnings
	cd web && npm run typecheck
	node --check docs/site/data.js && node --check docs/site/app.js

fmt:
	cargo fmt --all

run:
	cargo run --release --bin octopai-node -- --config config/local_mesh.toml

image:
	@test -n "$(CONTAINER_RT)" || { echo "Error: install Podman (https://podman.io/docs/installation) or Docker (https://docs.docker.com/get-started/get-docker/)"; exit 1; }
	case "$(CONTAINER_RT)" in \
		*podman) "$(CONTAINER_RT)" build --format docker -t octopai:$(VERSION) -f Containerfile . ;; \
		*) "$(CONTAINER_RT)" build -t octopai:$(VERSION) -f Containerfile . ;; \
	esac

compose-up:
	@test -n "$(CONTAINER_RT)" || { echo "Error: install Podman (https://podman.io/docs/installation) or Docker (https://docs.docker.com/get-started/get-docker/)"; exit 1; }
	"$(CONTAINER_RT)" compose -f compose.yaml up -d

compose-down:
	@test -n "$(CONTAINER_RT)" || { echo "Error: install Podman (https://podman.io/docs/installation) or Docker (https://docs.docker.com/get-started/get-docker/)"; exit 1; }
	"$(CONTAINER_RT)" compose -f compose.yaml down

sync-brand:
	mkdir -p web/public/brand/svg docs/site/assets/brand/svg
	cp -f assets/brand/*.png assets/brand/*.jpg assets/brand/*.ico assets/brand/site.webmanifest web/public/brand/
	cp -f assets/brand/*.png assets/brand/*.jpg assets/brand/*.ico assets/brand/site.webmanifest docs/site/assets/brand/
	cp -f assets/brand/svg/*.svg web/public/brand/svg/
	cp -f assets/brand/svg/*.svg docs/site/assets/brand/svg/
	cp -f assets/brand/favicon.ico web/public/favicon.ico
	cp -f assets/brand/site.webmanifest web/public/site.webmanifest

clean:
	cargo clean
	rm -rf web/dist web/coverage
