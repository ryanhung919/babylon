#!/usr/bin/env bash
# `just check`: the format check, lint and tests, then a note that they passed
# on this exact code. `check.sh --passed`, `just checked`, says whether they
# did, so a reviewer of a commit its author checked does not run them again.
#
# "This exact code" is the Git tree of every file in the working tree that
# Git does not ignore, committed or not. The notes are empty files named by
# tree in the repository's Git folder, which all its worktrees share.
set -euo pipefail

notes="$(git rev-parse --path-format=absolute --git-common-dir)/babylon-checked"

# Hashed through a copy of the index, so what is staged stays as it is. The
# copy keeps the index's time (`-p`): Git compares a file's content only when
# it is not older than the index, and else misses an edit of the same size
# made in the same second.
tree() {
    local index
    index="$(mktemp)"
    cp -p "$(git rev-parse --path-format=absolute --git-path index)" "${index}"
    GIT_INDEX_FILE="${index}" git add --all -- "$(git rev-parse --show-toplevel)"
    GIT_INDEX_FILE="${index}" git write-tree
    rm -f "${index}"
}

now="$(tree)"
if [[ "${1:-}" == --passed ]]; then
    if [[ -f "${notes}/${now}" ]]; then
        echo "\`just check\` passed on exactly this code, at $(date -r "${notes}/${now}" '+%Y-%m-%d %H:%M')"
        exit 0
    fi
    echo "\`just check\` has not passed on exactly this code: run it" >&2
    exit 1
fi

just fmt-check lint test

# Code that changed meanwhile was checked in part only.
if [[ "$(tree)" != "${now}" ]]; then
    echo "note: the code changed while it was checked, so this pass is not recorded"
    exit 0
fi
mkdir -p "${notes}"
find "${notes}" -type f -mtime +14 -delete
touch "${notes}/${now}"
