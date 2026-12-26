# OctopAI v2.0.0 — Build, Test & Run Targets
# Authors: Ash Mozano (https://github.com/amozano), Lars Mæhlum (https://github.com/maehluml)

VERSION := $(shell cat VERSION)
CONTAINER_RT ?= $(shell command -v podman 2>/dev/null || command -v docker 2>/dev/null)
CONTAINER_BUILD_FLAGS ?=
# Same Rust image as stage 2 of the Containerfile (tag@digest).
RUST_IMAGE := docker.io/library/rust:1.100.1-alpine3.24@sha256:8dff9d92dbf2ec89a5f1dca2cc9f1e8fff245268023e8697a1c219c5c175f31d

.PHONY: help build build-rust build-rust-podman build-web test test-rust test-rust-podman test-web lint lint-podman fmt run image compose-up compose-down sync-brand clean

help:
	@echo "OctopAI v$(VERSION) targets:"
	@echo "  make help              Show this target list"
	@echo "  make build             Build Rust binaries and React Studio UI"
	@echo "  make build-rust        Build octopai-node and octopai-cli (release, locked)"
	@echo "  make build-rust-podman Build release binaries inside Podman (for restricted hosts)"
	@echo "  make build-web         Install/build web/ into web/dist"
	@echo "  make test              Run Rust workspace and web unit/integration tests"
	@echo "  make test-rust         Run cargo test --workspace --locked on the host"
	@echo "  make test-rust-podman  Run cargo test --workspace --locked inside Podman (rust:1.100.1-alpine3.24)"
	@echo "  make test-web          Run web Vitest suite with coverage thresholds"
	@echo "  make lint              Run clippy, rustfmt check, TypeScript check, and Docs SPA syntax check"
	@echo "  make lint-podman       Run Rust fmt + clippy inside Podman, plus web typecheck and Docs SPA check"
	@echo "  make fmt               Format Rust workspace"
	@echo "  make run               Start octopai-node with config/local_mesh.toml"
	@echo "  make image             Build OCI container image octopai:$(VERSION) (Podman primary, Docker fallback)"
	@echo "  make compose-up        Start the two-node compose stack (requires podman-compose or docker compose)"
	@echo "  make compose-down      Stop and remove the two-node compose stack"
	@echo "  make sync-brand        Sync assets/brand into web/public/brand and docs/site/assets/brand"
	@echo "  make clean             Remove build outputs"

build: build-web build-rust

build-rust:
	cargo build --release --locked --bins

build-rust-podman:
	@command -v podman >/dev/null 2>&1 || { echo "Error: install Podman (https://podman.io/docs/installation)"; exit 1; }
	podman run --rm -v "$(CURDIR):/workspace:Z" -w /workspace -e CARGO_TARGET_DIR=/workspace/target/podman $(RUST_IMAGE) \
		sh -c 'apk add --no-cache musl-dev gcc g++ make pkgconf && cargo build --release --locked --bins'

build-web:
	cd web && ([ -f node_modules/.package-lock.json ] && [ node_modules/.package-lock.json -nt package.json ] || npm install --no-fund) && npm run build

test: test-rust test-web

test-rust:
	cargo test --workspace --locked

test-rust-podman:
	@command -v podman >/dev/null 2>&1 || { echo "Error: install Podman (https://podman.io/docs/installation)"; exit 1; }
	podman run --rm -v "$(CURDIR):/workspace:Z" -w /workspace -e CARGO_TARGET_DIR=/workspace/target/podman $(RUST_IMAGE) \
		sh -c 'apk add --no-cache musl-dev gcc g++ make pkgconf && cargo test --workspace --locked'

test-web:
	cd web && npx vitest run --coverage

lint:
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets --locked -- -D warnings
	cd web && npm run typecheck
	node --check docs/site/data.js && node --check docs/site/app.js

lint-podman:
	@command -v podman >/dev/null 2>&1 || { echo "Error: install Podman (https://podman.io/docs/installation)"; exit 1; }
	podman run --rm -v "$(CURDIR):/workspace:Z" -w /workspace -e CARGO_TARGET_DIR=/workspace/target/podman $(RUST_IMAGE) \
		sh -c 'apk add --no-cache musl-dev gcc g++ make pkgconf && rustup component add rustfmt clippy && cargo fmt --all -- --check && cargo clippy --workspace --all-targets --locked -- -D warnings'
	cd web && npm run typecheck
	node --check docs/site/data.js && node --check docs/site/app.js

fmt:
	cargo fmt --all

run:
	cargo run --release --bin octopai-node -- --config config/local_mesh.toml

image:
	@test -n "$(CONTAINER_RT)" || { echo "Error: install Podman (https://podman.io/docs/installation) or Docker (https://docs.docker.com/get-started/get-docker/)"; exit 1; }
	case "$(CONTAINER_RT)" in \
		*podman) "$(CONTAINER_RT)" build --format docker $(CONTAINER_BUILD_FLAGS) -t octopai:$(VERSION) -f Containerfile . ;; \
		*) "$(CONTAINER_RT)" build $(CONTAINER_BUILD_FLAGS) -t octopai:$(VERSION) -f Containerfile . ;; \
	esac

compose-up:
	@test -n "$(CONTAINER_RT)" || { echo "Error: install Podman (https://podman.io/docs/installation) or Docker (https://docs.docker.com/get-started/get-docker/)"; exit 1; }
	"$(CONTAINER_RT)" compose -f compose.yaml up -d || { echo "Tip: install podman-compose (https://github.com/containers/podman-compose#installation) or Docker Compose (https://docs.docker.com/compose/install/)"; exit 1; }

compose-down:
	@test -n "$(CONTAINER_RT)" || { echo "Error: install Podman (https://podman.io/docs/installation) or Docker (https://docs.docker.com/get-started/get-docker/)"; exit 1; }
	"$(CONTAINER_RT)" compose -f compose.yaml down || { echo "Tip: install podman-compose (https://github.com/containers/podman-compose#installation) or Docker Compose (https://docs.docker.com/compose/install/)"; exit 1; }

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
