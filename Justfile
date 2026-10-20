# Loom tasks. `just` lists them.
set windows-shell := ["powershell.exe", "-NoLogo", "-NoProfile", "-Command"]
set shell := ["bash", "-cu"]

desktop := "apps/desktop"

default:
    @just --list --unsorted

# --- install ---------------------------------------------------------------

# Build (release) and install for this user: PATH, Start menu, Apps & features
install *args:
    powershell -NoProfile -ExecutionPolicy Bypass -File scripts/install.ps1 {{args}}

# Faster debug build install
install-debug:
    just install -DebugBuild

# Pull loom + openvfs, rebuild if anything changed
update:
    just install -Update

# Also make Loom the nxm:// handler
install-nxm:
    just install -Nxm

uninstall:
    just install -Uninstall

# --- develop ---------------------------------------------------------------

# Cross-compile the Windows binaries from WSL (needs cargo-xwin, ninja, clang)
# and stage them where install.ps1 looks, so `just install-windows` can put
# them on Windows.
build-windows:
    ./scripts/build-windows.sh

# Cross-compile for Windows and install on Windows
install-windows:
    ./scripts/build-windows.sh --install

# The desktop app with hot reload
dev:
    cd {{desktop}}; npx tauri dev

# Run the CLI from source: `just loom doctor skyrimse`
loom *args:
    cargo run -q -p loom-cli -- {{args}}

# MCP server on stdio, from source
mcp:
    cargo run -q -p loom-cli -- mcp

build:
    cargo build --workspace
    cd {{desktop}}; npm run build

# Install desktop JS dependencies
deps:
    cd {{desktop}}; npm ci

# --- check -----------------------------------------------------------------

fmt:
    cargo fmt --all

lint:
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo test --workspace

# TypeScript typecheck + the Tauri crate
check-desktop:
    cd {{desktop}}; npm run check
    cd {{desktop}}/src-tauri; cargo check

# Everything CI runs, plus the desktop app
check: fmt lint test check-desktop

# --- UI --------------------------------------------------------------------

# Headless screenshots of every screen from mock data (default: docs/screenshots)
shots *out:
    cd {{desktop}}; npm run build:mock
    python scripts/ui-shots.py {{out}}

# Re-record the mock fixtures from a real library: `just fixtures skyrimse`
fixtures game:
    cargo build -p loom-cli
    python scripts/ui-fixtures.py {{game}}

# --- plugins ---------------------------------------------------------------

# Regenerate marketplace entries after bumping an official plugin
sync-marketplace:
    cargo build -p loom-cli
    python scripts/sync-marketplace.py
