#!/usr/bin/env bash
# Sets the project up on this machine: `just setup` runs it. It installs only
# what is missing, asks no question and never uses sudo.
set -euo pipefail
cd "$(dirname "$0")/.."
exec </dev/null

say() { printf 'setup: %s\n' "$*"; }
# What the setup went on without. A program that runs it can tell by the mark.
warn() { say "warning: $*"; }
have() { command -v "$1" >/dev/null 2>&1; }

tools=(PROJECT_TOOLS)
# CI makes no commit, so it needs no Git hooks.
[ -n "${CI:-}" ] || tools+=(lefthook)
missing=()
for tool in "${tools[@]}"; do
    have "$tool" || missing+=("$tool")
done
[ "${#missing[@]}" -eq 0 ] || say "missing: ${missing[*]}"

PROJECT_INSTALL

[ -z "${CI:-}" ] || exit 0

# A commit works without lefthook, so nothing below fails the setup.
if ! have lefthook && have brew; then
    say "installing lefthook with Homebrew"
    HOMEBREW_NO_ASK=1 HOMEBREW_NO_INSTALL_CLEANUP=1 brew install lefthook || true
fi
if ! have lefthook; then
    warn "lefthook is not installed, so no Git hook checks a commit here."
    warn "Install it as https://lefthook.dev/install/ says, then run 'just setup' again."
    exit 0
fi
for hook in pre-commit commit-msg; do
    if ! grep -qs lefthook "$(git rev-parse --git-path "hooks/$hook")"; then
        lefthook install || warn "the Git hooks are not active, so none checks a commit here."
        break
    fi
done
