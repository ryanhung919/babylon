# Run the project
dev:
    cargo run

# Format the code
fmt:
    cargo fmt --all

[private]
fmt-check:
    cargo fmt --all --check

# Run the linter, for which a warning is an error
lint:
    cargo clippy --workspace --all-targets --locked -- -D warnings

# The two pre-commit checks (lefthook.yml). rustfmt takes the staged files, and
# the modules they declare. clippy has no check of a single file.
[positional-arguments]
[private]
fmt-staged +files:
    rustfmt --check --edition "$(sed -n 's/^edition = "\(.*\)"$/\1/p' Cargo.toml)" -- "$@"

[private]
lint-staged +files: lint

# Run the tests
test:
    cargo nextest run --workspace --locked

# Build the program into target/release/
build:
    cargo build --workspace --release --locked
