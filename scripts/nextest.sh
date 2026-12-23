#!/usr/bin/env bash
# `cargo nextest run` with its arguments, for `just test`, `just test-one` and
# `just stress`, under a PATH cut down to what the tests need: the folders
# of `cargo`, `rustc` and `cargo-nextest`, of `just` and `git`, and the
# system's. A
# test that finds a program of the owner's, such as `claude` or `codex`, on
# PATH passes here and fails in CI, so none is left on it: a test that needs
# one gives itself a stand-in. `just live` does not come here: its sessions
# need the real programs. `uv` often lives beside `claude` in ~/.local/bin, so
# its path is handed over in BABYLON_TEST_UV, for the tests that run the real
# one, and so are those of `fnm` and `pnpm`, in variables of the same form. `just e2e` names the programs whose folders it needs as well in
# BABYLON_TEST_PROGRAMS.
set -euo pipefail

path=""
add() {
    case ":${path}:" in *":$1:"*) return ;; esac
    path="${path:+${path}:}$1"
}
for program in cargo rustc cargo-nextest just git ${BABYLON_TEST_PROGRAMS:-}; do
    found="$(command -v "${program}" || true)"
    case "${found}" in
        /*) add "$(dirname "${found}")" ;;
        *) [[ "${program}" != cargo ]] || {
            echo "error: no \`cargo\` on PATH; run \`just setup\`" >&2
            exit 1
        } ;;
    esac
done
for folder in /usr/bin /bin /usr/sbin /sbin; do add "${folder}"; done

BABYLON_TEST_UV="$(command -v uv || true)"
BABYLON_TEST_FNM="$(command -v fnm || true)"
BABYLON_TEST_PNPM="$(command -v pnpm || true)"
export BABYLON_TEST_UV BABYLON_TEST_FNM BABYLON_TEST_PNPM

# CI runs on a machine unlike the owner's, and takes minutes to: one run there
# names every test that fails.
PATH="${path}" exec cargo nextest run ${CI:+--no-fail-fast} "$@"
