#!/usr/bin/env bash
# `just check`: the format check, lint and tests, then a note that they passed
# on this commit's code. `check.sh --passed`, `just checked`, says whether
# they did, so a reviewer does not run again what the author just ran.
#
# Only a checkout with nothing uncommitted has a note: some of the checks
# read tracked files alone. The notes are empty files named by the commit's
# tree, in the repository's Git folder, which all its worktrees share.
set -euo pipefail

# The tree of the commit checked out, or nothing when a file differs from it.
tree() {
    local changed
    changed="$(git status --porcelain)" && [[ -z "${changed}" ]] && git rev-parse 'HEAD^{tree}'
}

notes="$(git rev-parse --path-format=absolute --git-common-dir)/babylon-checked"
now="$(tree || true)"

if [[ "${1:-}" == --passed ]]; then
    uncommitted=""
    [[ -n "${now}" ]] || uncommitted=", with uncommitted changes"
    at="$(git log -1 --format='%h %s')"
    if [[ -n "${now}" && -f "${notes}/${now}" ]]; then
        echo "\`just check\` passed on the code of ${at}"
        exit 0
    fi
    echo "\`just check\` has not passed on this code (${at}${uncommitted}): run it" >&2
    exit 1
fi

just fmt-check lint test

# Not for code that changed meanwhile, which was checked in part only. The
# checks passed, so a note that cannot be written changes no result.
if [[ -n "${now}" && "$(tree || true)" == "${now}" ]]; then
    { mkdir -p "${notes}" && find "${notes}" -type f -mtime +14 -delete && touch "${notes}/${now}"; } ||
        echo "note: this pass could not be recorded for \`just checked\`" >&2
fi
