set shell := ["sh", "-eu", "-c"]

cargo := env("CARGO", "cargo")
default_port := env("PORT", "5173")

# Prepend active rustup toolchain bin on macOS Homebrew installs so cargo/rustdoc avoid ~/.rustup/tmp proxy writes.
_path_setup := 'if [ -x /opt/homebrew/opt/rustup/bin/cargo ]; then tc=$(ls -d "$HOME"/.rustup/toolchains/stable-*/bin 2>/dev/null | head -n 1 || true); export PATH="${tc:+$tc:}/opt/homebrew/opt/rustup/bin:$PATH"; fi'

# List available developer recipes
[private]
default:
    @just --list

# Install Rust WASM target, npm packages, and Playwright Chromium
setup:
    #!/usr/bin/env sh
    set -eu
    {{ _path_setup }}
    rustup target add wasm32-unknown-unknown
    npm ci
    npx playwright install chromium

# Build WASM bundle and start local preview server on http://127.0.0.1:<port>
dev port=default_port:
    #!/usr/bin/env sh
    set -eu
    {{ _path_setup }}
    {{ cargo }} xtask build-web
    {{ cargo }} xtask serve --port {{ port }}

# Auto-format all Rust workspace code
fmt:
    {{ _path_setup }}; {{ cargo }} fmt --all

[private]
fmt-check:
    {{ _path_setup }}; {{ cargo }} fmt --all -- --check

# Run static architecture, license, clippy (native + wasm32 + benches), and E2E TypeScript checks
lint:
    #!/usr/bin/env sh
    set -eu
    {{ _path_setup }}
    {{ cargo }} xtask check-architecture
    {{ cargo }} xtask check-licenses
    {{ cargo }} clippy --workspace --all-targets -- -D warnings
    {{ cargo }} clippy --package opensun-web --target wasm32-unknown-unknown -- -D warnings
    npm run typecheck

# Run unit, scientific reference, and Rust integration tests
test:
    {{ _path_setup }}; {{ cargo }} test --workspace

# Full local CI gate (fmt --check + lint + test)
check: fmt-check lint test

# Build production WebAssembly + MapLibre web bundle in dist/
build:
    {{ _path_setup }}; {{ cargo }} xtask build-web

# Verify Rust doctests, runnable examples, rustdoc (-D warnings), and Markdown/HTML asset links
docs-check:
    #!/usr/bin/env sh
    set -eu
    {{ _path_setup }}
    {{ cargo }} test --doc --workspace
    {{ cargo }} test --examples --workspace
    RUSTDOCFLAGS="-D warnings" {{ cargo }} doc --no-deps --workspace
    python3 -c '
    import pathlib, re, sys
    fence = re.compile(r"```.*?```", re.S)
    md_link = re.compile(r"\[[^\]]*\]\(([^)]+)\)")
    html_attr = re.compile(r"""\b(?:src|srcset)=["\x27]([^"\x27]+)["\x27]""")
    raw_prefix = "https://raw.githubusercontent.com/mgummich/shadowcalculator/main/"
    repo_root = pathlib.Path(".").resolve()
    skip_dirs = {".git", "target", "node_modules", "dist", "artifacts"}
    md_files = sorted(p for p in pathlib.Path(".").rglob("*.md") if not (set(p.parts) & skip_dirs))
    bad = []
    for md in md_files:
        body = fence.sub("", md.read_text(encoding="utf-8"))
        targets = [m.group(1) for m in md_link.finditer(body)]
        for attr in (m.group(1) for m in html_attr.finditer(body)):
            targets.extend(part.strip().split()[0] for part in attr.split(",") if part.strip())
        for raw_target in targets:
            raw = raw_target.split("#")[0].strip()
            if not raw:
                continue
            if raw.startswith(raw_prefix):
                rel_asset = raw[len(raw_prefix):]
                if not (repo_root / rel_asset).resolve().exists():
                    bad.append(f"{md}: broken raw.githubusercontent.com asset -> {rel_asset}")
                continue
            if raw.startswith(("http://", "https://", "mailto:", "data:", "<")):
                continue
            if not (md.parent / raw).resolve().exists():
                bad.append(f"{md}: broken link -> {raw}")
    if bad:
        print("\n".join(bad))
        sys.exit(1)
    print(f"Docs check passed ({len(md_files)} Markdown files, 0 broken Markdown/HTML links).")
    '
