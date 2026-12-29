#!/usr/bin/env bash
# Provisions everything Babylon needs to build, on a machine that has only
# `just` (ADR 0014, ADR 0015). Run it through `just setup`.
#
# Every step checks for its own result first, so running this again changes
# nothing. It never prompts and never uses sudo.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

cargo_home="${CARGO_HOME:-$HOME/.cargo}"
# rustup puts cargo, rustc and rustup itself here. Adding it to PATH lets the
# steps below use them in the same run that installed them.
export PATH="$cargo_home/bin:$PATH"

build_dir_value='{cargo-cache-home}/build/{workspace-path-hash}'
brew_tools=(cargo-nextest fnm hyperfine lefthook pnpm uv)

say() { printf 'setup: %s\n' "$*"; }
fail() {
    printf 'setup: error: %s\n' "$*" >&2
    exit 1
}

if [ "$(id -u)" -eq 0 ]; then
    fail "run 'just setup' as your own user, not as root or with sudo"
fi

# Before anything is downloaded or changed: nothing here works elsewhere.
[ "$(uname -s)" = Darwin ] || fail "Babylon supports macOS only"

rustup_was_installed=false

# 1. rustup, the official Rust toolchain manager, with the minimal profile.
install_rustup() {
    if command -v rustup >/dev/null 2>&1; then
        say "rustup: already installed ($(command -v rustup))"
        return
    fi
    command -v curl >/dev/null 2>&1 || fail "curl is needed to download rustup"
    say "rustup: installing from https://sh.rustup.rs (minimal profile)"
    # --default-toolchain none: no floating 'stable' toolchain is installed;
    # each repository pins its own in rust-toolchain.toml.
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs |
        sh -s -- -y --profile minimal --default-toolchain none
    rustup_was_installed=true
}

# 2. The toolchain pinned in rust-toolchain.toml, with clippy and rustfmt.
install_toolchain() {
    local channel installed
    channel="$(sed -n 's/^channel *= *"\(.*\)"$/\1/p' rust-toolchain.toml)"
    [ -n "$channel" ] || fail "rust-toolchain.toml names no channel"
    if grep -q "^$channel-" <<<"$(rustup toolchain list)" &&
        installed="$(rustup component list --installed --toolchain "$channel")" &&
        grep -q '^clippy' <<<"$installed" &&
        grep -q '^rustfmt' <<<"$installed"; then
        say "Rust $channel: already installed with clippy and rustfmt"
        return
    fi
    say "Rust $channel: installing with clippy and rustfmt"
    # With no arguments, rustup installs the toolchain this directory's
    # rust-toolchain.toml names, with its components and profile.
    rustup toolchain install
}

# 3. Standalone tools, as prebuilt binaries from Homebrew (ADR 0014).
install_brew_tools() {
    local tool missing=()
    for tool in "${brew_tools[@]}"; do
        if command -v "$tool" >/dev/null 2>&1; then
            say "$tool: already installed ($(command -v "$tool"))"
        else
            missing+=("$tool")
        fi
    done
    [ "${#missing[@]}" -eq 0 ] && return
    if ! command -v brew >/dev/null 2>&1; then
        fail "Homebrew is needed to install: ${missing[*]}. Install it from https://brew.sh (its installer asks for your password, so setup does not run it), then run 'just setup' again."
    fi
    say "installing with Homebrew: ${missing[*]}"
    # No cleanup pass: installing these must not remove old versions of
    # anything else Homebrew manages. And no question: Homebrew asks by default.
    HOMEBREW_NO_ASK=1 HOMEBREW_NO_INSTALL_CLEANUP=1 HOMEBREW_NO_ENV_HINTS=1 brew install "${missing[@]}"
}

# 4. User-level Cargo configuration: intermediate build files go to one central
#    directory, ~/.cargo/build/. An existing configuration is kept; only the
#    build-dir setting is added to it.
configure_build_dir() {
    local config backup
    # Cargo reads the legacy name 'config' in preference to 'config.toml'.
    if [ -f "$cargo_home/config" ]; then
        config="$cargo_home/config"
    else
        config="$cargo_home/config.toml"
    fi

    if [ ! -e "$config" ]; then
        mkdir -p "$cargo_home"
        printf '%s\n' \
            '# Written by Babylon'"'"'s `just setup` (ADR 0014). Intermediate build files' \
            '# for every Rust project go under ~/.cargo/build/, one folder per workspace.' \
            '[build]' \
            "build-dir = \"$build_dir_value\"" >"$config"
        say "Cargo: created $config with the central build directory"
        return
    fi

    # Any uncommented build-dir key: as `build-dir =` under [build], as the
    # dotted `build.build-dir =`, or inside an inline `build = { ... }`.
    if grep -Eq '^[^#]*(^|[^[:alnum:]_-])build-dir[[:space:]]*=' "$config"; then
        say "Cargo: $config already sets build-dir; left as it is"
        return
    fi

    local by_hand="Add this under its [build] table by hand: build-dir = \"$build_dir_value\""
    # An inline `build = { ... }` table cannot take another key from outside.
    if grep -Eq '^[[:space:]]*build[[:space:]]*=' "$config"; then
        fail "$config defines build as an inline table, so setup left it unchanged. $by_hand"
    fi

    # Cargo reads the user-level configuration on every command, so the
    # check after the edit below only means something if Cargo could read
    # the file before it.
    if ! cargo metadata --no-deps --offline --format-version 1 >/dev/null 2>&1; then
        fail "Cargo cannot read $config as it is, before setup changed anything, so setup left it unchanged. Fix it, then run 'just setup' again."
    fi

    # The file is never written in place: the new text goes to a temporary
    # file beside the file the path really leads to (so a symlink stays a
    # symlink), made as a copy of it (so it has the same permissions), and
    # is then renamed over it. An interruption leaves the old file whole.
    local real target temporary
    real="$config"
    while [ -L "$real" ]; do
        target="$(readlink "$real")"
        case "$target" in
        /*) real="$target" ;;
        *) real="$(dirname "$real")/$target" ;;
        esac
    done
    backup="$(mktemp)"
    temporary="$(mktemp "$(dirname "$real")/.$(basename "$real").babylon-XXXXXX")"
    # shellcheck disable=SC2064 # expand now: the names are local
    trap "rm -f '$temporary' '$backup'" EXIT
    trap 'exit 1' HUP INT TERM
    cp "$real" "$backup"
    cp -p "$real" "$temporary"
    if grep -Eq '^[[:space:]]*\[build\][[:space:]]*(#.*)?$' "$backup"; then
        # Add the key as the first line of the existing [build] table.
        awk -v line="build-dir = \"$build_dir_value\"" '
            { print }
            !done && /^[[:space:]]*\[build\][[:space:]]*(#.*)?$/ { print line; done = 1 }
        ' "$backup" >"$temporary"
    else
        # No [build] table: add the key at the top of the file, before any
        # table header, as a dotted key, which stays valid even if the file
        # already sets other build.* keys that way.
        {
            printf '# Added by Babylon'"'"'s `just setup` (ADR 0014).\n'
            printf 'build.build-dir = "%s"\n\n' "$build_dir_value"
            cat "$backup"
        } >"$temporary"
    fi
    mv -f "$temporary" "$real"

    # Cargo could read the file before, so if it cannot now, the edit is
    # why. Put the original back the same way.
    if ! cargo metadata --no-deps --offline --format-version 1 >/dev/null 2>&1; then
        cp -p "$real" "$temporary"
        cat "$backup" >"$temporary"
        mv -f "$temporary" "$real"
        fail "Cargo could not read $config after build-dir was added, so its original content was restored. $by_hand"
    fi
    rm -f "$backup"
    trap - EXIT HUP INT TERM
    say "Cargo: added the central build directory to $config"
}

# 5. Git hooks: lefthook's pre-commit hook checks format, lint and the
# glossary; its commit-msg hook checks the message.
activate_git_hooks() {
    local name hook active=true
    for name in pre-commit commit-msg; do
        hook="$(git rev-parse --git-path "hooks/$name")"
        if ! { [ -f "$hook" ] && grep -q lefthook "$hook"; }; then
            active=false
        fi
    done
    if [ "$active" = true ]; then
        say "Git hooks: already active"
        return
    fi
    say "Git hooks: activating with lefthook"
    lefthook install
}

install_rustup
install_toolchain
install_brew_tools
configure_build_dir
activate_git_hooks

say "done. Run 'just check' to build and test."
if [ "$rustup_was_installed" = true ]; then
    say "rustup added cargo to your shell's PATH. Open a new terminal to use cargo outside 'just'."
fi
