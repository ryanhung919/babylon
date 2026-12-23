# Run the project
dev:
    {{ run }} dev

# Format the code
fmt:
    {{ run }} format

[private]
fmt-check:
    {{ run }} format-check

# Run the linter and the type checker
lint:
    {{ run }} lint
    {{ run }} typecheck

# The two pre-commit checks (lefthook.yml), of the staged files only
[positional-arguments]
[private]
fmt-staged +files:
    {{ run }} format-check --no-error-on-unmatched-pattern "$@"

[positional-arguments]
[private]
lint-staged +files:
    {{ run }} lint --no-error-on-unmatched-pattern "$@"

# Run the tests
test:
    {{ run }} test

# Build the project with the `build` script of package.json
build:
    {{ run }} build
