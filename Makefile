# purr: PR review for the AI age
.PHONY: ui install build dev test
REPO ?= .

ui:
	cd ui && bun install && bun run build

# Release binary with the UI embedded, installed to ~/.cargo/bin/purr
install: ui
	cargo install --path src-tauri --features custom-protocol

build: ui
	cargo build --release --features custom-protocol

# Hot-reloading UI. Usage: make dev REPO=~/code/project ARGS="main feature"
dev:
	cd ui && bun run dev & \
	cargo run -- -C "$(REPO)" $(ARGS); \
	kill %1 2>/dev/null || true

test:
	cargo test
	cd ui && bunx tsc --noEmit
