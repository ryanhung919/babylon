#!/usr/bin/env bash
# The live suite, `just live [provider]` (see "The live suite" in the
# README): the live cases of every installed provider, or of the one named,
# in one `cargo nextest` run whose result is theirs alone. A provider whose
# program is not on PATH is skipped with one line.
#
# Each provider's cases run on one version: the one upkeep names in the
# provider's BABYLON_LIVE_<NAME>_VERSION, or, run by hand, the one its
# program reports. A case fails a session that ran on another.
set -euo pipefail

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
        echo "live suite: ${title} is not installed (no \`${provider}\` on PATH); its cases are skipped"
        continue
    fi
    version="${!variable:-}"
    if [[ -z "${version}" ]]; then
        printed="$("${provider}" --version)"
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
exec cargo nextest run -p babylon --locked --test live --run-ignored only --no-fail-fast \
    --success-output immediate --failure-output immediate -E "${filter}"
