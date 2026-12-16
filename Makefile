# OctopAI v1.0.1 — Build, Test & Run Targets
# Author: Prof Ash (ash@keyexchange.org)

VERSION := $(shell cat VERSION)
CONTAINER_RT ?= $(shell command -v podman 2>/dev/null || command -v docker 2>/dev/null)

.PHONY: help build build-rust build-web test test-rust test-web lint fmt run image sync-brand clean

help:
	@echo "OctopAI v$(VERSION) targets:"
	@echo "  make build       Build Rust binaries and React Studio UI"
	@echo "  make build-rust  Build octopai-node and octopai-cli (release)"
	@echo "  make build-web   Install/build web/ into web/dist"
	@echo "  make test        Run Rust workspace and web unit/integration tests"
	@echo "  make lint        Run clippy, rustfmt check, and TypeScript check"
	@echo "  make fmt         Format Rust workspace"
	@echo "  make run         Start octopai-node with config/local_mesh.toml"
	@echo "  make image       Build OCI container image octopai:$(VERSION)"
	@echo "  make sync-brand  Sync assets/brand into web/public/brand and docs/site/assets/brand"
	@echo "  make clean       Remove build outputs"

build: build-web build-rust

build-rust:
	cargo build --release --bins

build-web:
	cd web && npm run build

test: test-rust test-web

test-rust:
	cargo test --workspace

test-web:
	cd web && npx vitest run --coverage

lint:
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets -- -D warnings
	cd web && npx tsc --noEmit

fmt:
	cargo fmt --all

run:
	cargo run --release --bin octopai-node -- --config config/local_mesh.toml

image:
	$(CONTAINER_RT) build -t octopai:$(VERSION) -f Containerfile .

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
