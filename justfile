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

# Run everything CI runs: format check, lint and tests, and in CI `just e2e`, after removing the build folders of removed workspaces
check: prune-builds
    scripts/check.sh

# Say whether `just check` already passed on the code of the commit checked out, in any worktree; fails when it has not
checked:
    scripts/check.sh --passed

# Remove the build folders under ~/.cargo/build of workspaces that are gone, and of unmarked ones unused for 3 days; and test folders as old in the temporary folder
prune-builds:
    -scripts/prune-builds.sh

# Leaves a marker in this workspace's build folder naming the workspace, so
# `prune-builds` can tell when the workspace is gone: Cargo records no
# workspace path there. Every recipe that builds runs it first.
[private]
mark-build:
    -scripts/prune-builds.sh --mark

# Format all Rust code in place
fmt:
    cargo fmt --all

[private]
fmt-check:
    cargo fmt --all --check

# The pre-commit format check (lefthook.yml): only the files given, the
# staged ones. Through `just`, so rustfmt is found by the PATH above even
# where ~/.cargo/bin is not on the shell's PATH.
[private]
[positional-arguments]
fmt-staged +files:
    rustfmt --edition 2024 --check "$@"

# Lint with clippy, any warning failing, and check file sizes, glossary terms, the provider boundary, ticket numbers in comments, the agent role files and the global rules
lint: mark-build file-size glossary provider-boundary ticket-numbers roles rules-check
    cargo clippy --workspace --all-targets --locked -- -D warnings

# Fails when a tracked Rust file under crates/ is over 40,000 bytes, naming
# each one. Agents that read such a file whole ran out of context in epic 1,
# so a file that grows past the limit is split by concern, never let through.
[private]
file-size:
    #!/usr/bin/env bash
    set -euo pipefail
    limit=40000
    # A pipe, not `< <(git ls-files ...)`: with pipefail a failing git fails
    # the recipe, where a process substitution's failure goes unseen and
    # an empty list passes.
    git ls-files -z -- 'crates/*.rs' | {
        over=()
        while IFS= read -r -d '' file; do
            # A tracked file deleted in the working tree has no size to check.
            [[ -f "${file}" ]] || continue
            size=$(( $(wc -c < "${file}") ))
            if (( size > limit )); then
                over+=("  ${file}: ${size} bytes")
            fi
        done
        if (( ${#over[@]} > 0 )); then
            echo "error: these Rust files are over ${limit} bytes, too big for an agent to read whole:" >&2
            printf '%s\n' "${over[@]}" >&2
            echo "Split each one by concern into files under ${limit} bytes, each opening with a //! line saying what it holds." >&2
            exit 1
        fi
    }

# Fails when a tracked file under crates/ uses a term GLOSSARY.md says to
# avoid, naming each line and the term to use instead. Epic 1 shipped "has
# no Babylon hook entry" where the glossary says "managed hook entry".
[private]
glossary:
    scripts/check-glossary.sh

# Fails when a tracked Rust file under crates/babylon/src/ outside provider/
# names a provider's module, naming each line. Provider-specific code lives
# under provider/<name>/ and is reached through `Provider` (ADR 0021). Also
# fails when one under install/ names a provider outside its tests: install
# and uninstall take every provider in a loop over `Provider::ALL`.
[private]
provider-boundary:
    scripts/check-provider-boundary.sh

# Fails when a comment in product code names a ticket (`#30`). A ticket is
# closed and forgotten; the comment gives the reason itself. Tests may name
# the ticket a case came from.
[private]
ticket-numbers:
    #!/usr/bin/env bash
    set -euo pipefail
    status=0
    found="$(git grep -nE '//.*#[0-9]+' -- 'crates/*/src/*.rs')" || status=$?
    # git grep exits 1 for no match, and higher when it could not look.
    if (( status > 1 )); then exit "${status}"; fi
    if [[ -n "${found}" ]]; then
        echo "error: these comments name a ticket:" >&2
        printf '%s\n' "${found}" >&2
        echo "Give the reason itself, or name the ADR that holds it." >&2
        exit 1
    fi

# Fails when the agent role files differ from their catalog. Fix Babylon's own
# with `uv run scripts/sync_agents.py`, and those a new project is given with
# `scripts/scaffold-roles.sh`.
[private]
roles:
    uv run --quiet scripts/sync_agents.py --check
    scripts/scaffold-roles.sh --check

# Write each agent's global rules in core/built/ from core/agents.toml
rules:
    uv run --quiet scripts/build_rules.py

# The same, then link them where each agent looks: run it from the main checkout, for a new agent or account
link-rules:
    uv run --quiet scripts/build_rules.py --link

# Fails when core/built/ differs from the parts it is built from.
[private]
rules-check:
    uv run --quiet scripts/build_rules.py --check

# Run all tests with cargo-nextest, with only cargo's, just's, git's and the system's folders on PATH
test: mark-build
    scripts/nextest.sh --workspace --locked

# Run the end-to-end tests of `babylon init`, which need the network, in a temporary home with the real tools; fails when it ran none
e2e: mark-build
    BABYLON_TEST_PROGRAMS="uv fnm pnpm lefthook" scripts/nextest.sh -p babylon --locked --test init --run-ignored only --no-tests fail -E 'test(/^e2e::/)'

# Run the tests whose names contain FILTER, e.g. `just test-one wide_characters`
test-one filter: mark-build
    scripts/nextest.sh --workspace --locked -E 'test(/{{ filter }}/)'

# Run the tests whose names contain FILTER in PROCS nextest processes at once, each RUNS times, to shake out races; prints each failing run's panic
stress filter runs="30" procs="5": mark-build
    scripts/stress.sh {{ quote(filter) }} {{ quote(runs) }} {{ quote(procs) }}

# Say whether a ticket is small enough for one implementer, from its acceptance criteria; fails when it should be split
ticket-size issue:
    scripts/check-ticket-size.sh {{ quote(issue) }}

# Build optimised release binaries into target/release/
build: mark-build
    cargo build --workspace --release --locked

# Run the performance gate on the no-op hook and the statusline against the committed baselines; absolute times are only printed
bench: build
    cargo bench -p babylon --locked --bench hook -- full --binary "{{ justfile_directory() }}/target/release/babylon"
    cargo bench -p babylon --locked --bench statusline -- full --binary "{{ justfile_directory() }}/target/release/statusline"

# Record the current measurements as the new baseline, then commit the file
bench-baseline: build
    cargo bench -p babylon --locked --bench hook -- record --binary "{{ justfile_directory() }}/target/release/babylon"
    cargo bench -p babylon --locked --bench statusline -- record --binary "{{ justfile_directory() }}/target/release/statusline"

# The part of the performance gate `install` runs: instructions and peak memory only, never time
[private]
bench-work: build
    cargo bench -p babylon --locked --bench hook -- work --binary "{{ justfile_directory() }}/target/release/babylon"
    cargo bench -p babylon --locked --bench statusline -- work --binary "{{ justfile_directory() }}/target/release/statusline"

# Run the live suite: headless sessions of every installed provider, or of the one named (`just live codex`), that cost tokens (see docs/upkeep.md). It writes nothing; `babylon upkeep` runs it and records the result
live provider="": live-where build
    BABYLON_LIVE_WHERE= scripts/live.sh {{ quote(provider) }}

[private]
live-where:
    BABYLON_LIVE_WHERE=1 scripts/live.sh

# Build a release, run check and the performance gate's work-done part, then activate the release and load the upkeep job
install: prune-builds build check bench-work
    target/release/babylon install --launchd

# Remove Babylon's managed hook entries, then unload the upkeep job and remove its file, then remove the installed programs
uninstall:
    #!/usr/bin/env bash
    set -euo pipefail
    # After a plain `babylon uninstall` the installed program is gone, but
    # launchd may still hold the job: the checkout's build unloads it then.
    babylon="${HOME}/.local/bin/babylon"
    if [[ ! -x "${babylon}" ]]; then
        cargo build -p babylon --release --locked
        babylon="{{ justfile_directory() }}/target/release/babylon"
    fi
    "${babylon}" uninstall --launchd
