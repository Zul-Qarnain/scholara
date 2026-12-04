set shell := ["bash", "-cu"]

# Verify Edition 1 (Headless: zero GPU/UI deps — fast agent loop)
verify-headless:
    cargo fmt --all -- --check
    cargo clippy --workspace --exclude scholara-ui --all-targets -- -D warnings
    cargo test --workspace --exclude scholara-ui

# Verify Full Workspace (Headless + GPUI Desktop)
verify-all:
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace

# Build ultra-lightweight headless binary
build-headless:
    cargo build --release -p scholara-cli

# Release-profile check for shippable binaries (scholara, scholara-d, scholara-mcp)
release-check:
    cargo build --release -p scholara-cli -p scholara-mcp

# Build native GPUI desktop app
build-desktop:
    cargo build --release -p scholara-ui

# Measure headless idle RSS against fixture DB
bench-ram-headless:
    cargo build --release -p scholara-cli
    ./scripts/bench_ram.sh target/release/scholara
