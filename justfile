# Babylon's task runner. Run `just` with no arguments to list the recipes.

set shell := ["bash", "-euo", "pipefail", "-c"]

# rustup installs cargo, rustc and rustup in ~/.cargo/bin. Putting that on
# PATH here lets `just check` work in the same terminal that just ran
# `just setup`, before the shell has picked up rustup's PATH change.
export PATH := env("CARGO_HOME", home_directory() / ".cargo") / "bin" + ":" + env("PATH")

[private]
default:
    @just --list

# Install the Rust toolchain and tools, configure Cargo, activate Git hooks
setup:
    scripts/setup.sh

# Run everything CI runs: format check, lint and tests
check: fmt-check lint test

# Format all Rust code in place
fmt:
    cargo fmt --all

[private]
fmt-check:
    cargo fmt --all --check

# Lint all crates and tests with clippy; any warning fails
lint:
    cargo clippy --workspace --all-targets --locked -- -D warnings

# Run all tests with cargo-nextest
test:
    cargo nextest run --workspace --locked

# Build optimised release binaries into target/release/
build:
    cargo build --workspace --release --locked
