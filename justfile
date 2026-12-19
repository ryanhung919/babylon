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

# Run the performance gate on the no-op hook against the committed baseline; absolute times are only printed
bench: build
    cargo bench -p babylon --locked --bench hook -- full --binary "{{ justfile_directory() }}/target/release/babylon"

# Record the current measurements as the new baseline, then commit the file
bench-baseline: build
    cargo bench -p babylon --locked --bench hook -- record --binary "{{ justfile_directory() }}/target/release/babylon"

# The part of the performance gate `install` runs: instructions and peak memory only, never time
[private]
bench-work: build
    cargo bench -p babylon --locked --bench hook -- work --binary "{{ justfile_directory() }}/target/release/babylon"

# Build a release, run check and the performance gate's work-done part, then activate the release
install: build check bench-work
    target/release/babylon install
