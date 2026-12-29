#!/usr/bin/env bash
# The live suite, `just live [provider]` (see "The live suite" in
# docs/upkeep.md): the live cases of every installed provider, or of the one named,
# in one `cargo nextest` run whose result is theirs alone. With no provider
# named, one whose program is not on PATH is skipped with one line; a named
# one that is absent is an error.
#
# Each provider's cases run on one version: the one upkeep names in the
# provider's BABYLON_LIVE_<NAME>_VERSION, or, run by hand, the one its
# program reports. A case fails a session that ran on another.
#
# With BABYLON_LIVE_WHERE set it only checks that the suite can run from this
# checkout, before `just live` makes a release build for it.
set -euo pipefail

# Some cases ask the health check, which compares the build with the
# repository's main checkout: from a worktree on another commit they fail
# whatever the build does, so none starts.
here="$(git rev-parse HEAD 2> /dev/null || true)"
main="$(git worktree list --porcelain 2> /dev/null | sed -n '1s/^worktree //p' || true)"
if [[ -n "${here}" && -n "${main}" ]]; then
    there="$(git -C "${main}" rev-parse HEAD 2> /dev/null || true)"
    if [[ "${here}" != "${there}" ]]; then
        echo "error: this checkout is at ${here:0:7} and the main checkout, ${main}, at ${there:0:7}: check out the commit to test there and run \`just live\` from it" >&2
        exit 1
    fi
fi

[[ -z "${BABYLON_LIVE_WHERE:-}" ]] || exit 0

case "${1:-}" in
    "") wanted=(claude codex) ;;
    claude | codex) wanted=("$1") ;;
    *)
        echo "error: no provider is named \`$1\`; name claude or codex, or none for every installed one" >&2
        exit 2
        ;;
esac

filters=()
for provider in "${wanted[@]}"; do
    case "${provider}" in
        claude) title="Claude Code" variable=BABYLON_LIVE_CLAUDE_VERSION ;;
        codex) title="Codex" variable=BABYLON_LIVE_CODEX_VERSION ;;
    esac
    if ! command -v "${provider}" > /dev/null; then
        if [[ -n "${1:-}" ]]; then
            # Named and absent is a failure: a run that started no case
            # must never read as one that passed.
            echo "error: ${title} is not installed (no \`${provider}\` on PATH), so none of its cases ran" >&2
            exit 1
        fi
        echo "live suite: ${title} is not installed (no \`${provider}\` on PATH); its cases are skipped"
        continue
    fi
    version="${!variable:-}"
    if [[ -z "${version}" ]]; then
        # Codex writes housekeeping files to its home even for this, so it
        # is given a folder of its own.
        elsewhere="$(mktemp -d)"
        printed="$(CODEX_HOME="${elsewhere}" "${provider}" --version)" || {
            rm -rf "${elsewhere}"
            echo "error: \`${provider} --version\` failed, so ${title}'s version is not known" >&2
            exit 1
        }
        rm -rf "${elsewhere}"
        case "${provider}" in
            # "2.1.353 (Claude Code)"
            claude) version="${printed%% *}" ;;
            # "codex-cli 0.179.0"
            codex) version="${printed##* }" ;;
        esac
    fi
    export "${variable}=${version}"
    echo "live suite: ${title} ${version}"
    filters+=("test(/^${provider}::/)")
done

(( ${#filters[@]} > 0 )) || exit 0
filter="${filters[0]}"
for more in "${filters[@]:1}"; do
    filter+=" | ${more}"
done
exec cargo nextest run --color never -p babylon --locked --test live --run-ignored only --no-fail-fast \
    --success-output immediate --failure-output immediate -E "${filter}"
