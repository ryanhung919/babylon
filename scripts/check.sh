#!/usr/bin/env bash
# `just check`: the format check, lint and tests, with CI set the end-to-end
# tests too, then a note that they passed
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

# One check at a time over all worktrees: several at once overload the
# machine, and tests with a time limit fail. `lockf` runs this script again
# with the lock held, and lets go of it when either of the two ends; what a
# test leaves running does not hold it. Given a file, `lockf` sleeps while
# it waits; given a file descriptor, it uses a whole core.
if [[ -z "${CI:-}" && -z "${BABYLON_CHECK_LOCKED:-}" ]] && command -v lockf > /dev/null; then
    lock="$(git rev-parse --path-format=absolute --git-common-dir)/babylon-check.lock"
    # Like the note below, a lock that cannot be made changes no result.
    if ! { : >> "${lock}"; } 2> /dev/null; then
        echo "note: no lock could be made, so this check may run beside another" >&2
    else
        lockf -k -s -t 0 "${lock}" true ||
            echo "waiting for the \`just check\` of another checkout to end"
        BABYLON_CHECK_LOCKED=1 exec lockf -k "${lock}" "$0"
    fi
fi
unset BABYLON_CHECK_LOCKED

if [[ -n "${CI:-}" ]]; then
    # A run there takes minutes to: it goes on to the end-to-end tests when
    # others fail, and then fails with those.
    failed=0
    just fmt-check lint test || failed=$?
    just e2e
    ((failed == 0)) || exit "${failed}"
else
    just fmt-check lint test
    echo "left out: the end-to-end tests of \`babylon init\`, which \`just e2e\` runs and CI always does"
fi

# Not for code that changed meanwhile, which was checked in part only. The
# checks passed, so a note that cannot be written changes no result.
if [[ -n "${now}" && "$(tree || true)" == "${now}" ]]; then
    { mkdir -p "${notes}" && touch "${notes}/${now}"; } ||
        echo "note: this pass could not be recorded for \`just checked\`" >&2
fi
