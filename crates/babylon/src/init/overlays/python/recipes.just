# Run the project
dev:
    uv run PROJECT_SCRIPT

# Sort the imports and format the code
fmt:
    uv run ruff check --select I --fix
    uv run ruff format

[private]
fmt-check:
    uv run --locked ruff format --check

# Run the linter and the type checker
lint:
    uv run --locked ruff check
    uv run --locked ty check

# The two pre-commit checks (lefthook.yml), of the staged files only
[positional-arguments]
[private]
fmt-staged +files:
    uv run --locked ruff format --check -- "$@"

[positional-arguments]
[private]
lint-staged +files:
    uv run --locked ruff check -- "$@"

# Run the tests
test:
    uv run --locked pytest

# Build the package into dist/
build:
    uv build
