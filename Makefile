# purr: PR review for the AI age
.PHONY: ui install build dev test app install-mac install-macos macos
REPO ?= .
APP_DIR ?= /Applications
BIN_DIR ?= $(HOME)/.local/bin

ui:
	cd ui && bun install && bun run build

# Release binary with the UI embedded, installed to ~/.cargo/bin/purr
install: ui
	cargo install --path src-tauri --features custom-protocol

build: ui
	cargo build --release --features custom-protocol

# Hot-reloading UI. Usage: make dev REPO=~/code/project ARGS="feature main"
dev:
	cd ui && bun run dev & \
	cargo run -- -C "$(REPO)" $(ARGS); \
	kill %1 2>/dev/null || true

test:
	cargo test
	cd ui && bunx tsc --noEmit

# macOS app bundle (target/release/bundle/macos/purr.app), so the Dock shows the paw icon
app: ui
	ui/node_modules/.bin/tauri build --bundles app

# Install purr.app into $(APP_DIR) and a `purr` launcher into $(BIN_DIR).
# The launcher runs the binary inside the bundle, so `purr` from any repo
# appears in the Dock as the app, with its icon.
install-mac: app
	rm -rf "$(APP_DIR)/purr.app"
	cp -R target/release/bundle/macos/purr.app "$(APP_DIR)/"
	mkdir -p "$(BIN_DIR)"
	printf '#!/bin/sh\n# PURR launcher: runs the app bundle so macOS shows its icon\nexec "$(APP_DIR)/purr.app/Contents/MacOS/purr" "$$@"\n' > "$(BIN_DIR)/purr"
	chmod +x "$(BIN_DIR)/purr"
	@echo "Installed $(APP_DIR)/purr.app and $(BIN_DIR)/purr"

# Aliases
install-macos macos: install-mac
