SHELL := /bin/sh
ifneq ($(wildcard /opt/homebrew/opt/rustup/bin/cargo),)
RUSTUP_TOOLCHAIN_BIN := $(firstword $(wildcard $(HOME)/.rustup/toolchains/stable-*/bin))
export PATH := /opt/homebrew/opt/rustup/bin:$(PATH)
ifneq ($(RUSTUP_TOOLCHAIN_BIN),)
export PATH := $(RUSTUP_TOOLCHAIN_BIN):$(PATH)
endif
endif

CARGO ?= cargo
PORT ?= 5173

.PHONY: setup dev fmt lint test check build docs-check

## Install Rust WASM target, npm packages, and Playwright Chromium
setup:
	rustup target add wasm32-unknown-unknown
	npm ci
	npx playwright install chromium

## Build WASM bundle and start local preview server on http://127.0.0.1:$(PORT)
dev:
	$(CARGO) xtask build-web
	$(CARGO) xtask serve --port $(PORT)

## Auto-format all Rust workspace code
fmt:
	$(CARGO) fmt --all

## Run static architecture, license, clippy (native + wasm32), and E2E TypeScript checks
lint:
	$(CARGO) xtask check-architecture
	$(CARGO) xtask check-licenses
	$(CARGO) clippy --workspace --all-targets -- -D warnings
	$(CARGO) clippy --package opensun-web --target wasm32-unknown-unknown -- -D warnings
	npm run typecheck

## Run unit, scientific reference, and Rust integration tests
test:
	$(CARGO) test --workspace

## Full local CI gate (format check + lint + test)
check:
	$(CARGO) fmt --all -- --check
	$(MAKE) lint
	$(MAKE) test

## Build production WebAssembly + MapLibre web bundle in dist/
build:
	$(CARGO) xtask build-web

## Verify Rust doctests, runnable examples, rustdoc generation, and local Markdown links
docs-check:
	$(CARGO) test --doc --workspace
	$(CARGO) test --examples --workspace
	RUSTDOCFLAGS="-D warnings" $(CARGO) doc --no-deps --workspace
	python3 -c '\
import pathlib, re, sys; \
fence = re.compile(r"```.*?```", re.S); \
link = re.compile(r"\[[^\]]+\]\(([^)]+)\)"); \
skip_dirs = {".git", "target", "node_modules", "dist", "artifacts"}; \
md_files = [p for p in pathlib.Path(".").rglob("*.md") if not (set(p.parts) & skip_dirs)]; \
bad = []; \
[bad.append(f"{md}: broken link -> {raw}") \
 for md in md_files \
 for raw in [m.group(1).split("#")[0].strip() for m in link.finditer(fence.sub("", md.read_text(encoding="utf-8")))] \
 if raw and not raw.startswith(("http://", "https://", "mailto:", "<")) and not (md.parent / raw).resolve().exists()]; \
print("\n".join(bad) if bad else f"Docs check passed ({len(md_files)} Markdown files, 0 broken links)."); \
sys.exit(1 if bad else 0)'
