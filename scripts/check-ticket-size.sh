#!/usr/bin/env bash
# `just ticket-size <issue>`: whether one implementer can finish a ticket,
# judged from its acceptance criteria (its `- [ ]` and `- [x]` items) before
# the orchestrator spawns one. It counts the criteria and the distinct
# commands they name in code spans, `babylon <command>` or
# `just <recipe>`, and exits 1 with one line saying to split the ticket when
# either is over its limit.
#
# Calibrated on epic 3: #58 (6 criteria, 2 commands) and #60 (11, 2) were
# each finished by one implementer; #61 (16, 3) took four and #62 (10, 4)
# three. The number of commands is what separates them: #62 has fewer
# criteria than #60.
set -euo pipefail

MAX_CRITERIA=12
MAX_COMMANDS=2
# Named by every ticket, so it says nothing about the ticket's size.
IGNORED_COMMANDS="just check"

if [[ $# -ne 1 ]]; then
    echo "usage: check-ticket-size.sh <issue number>" >&2
    exit 2
fi

case "$1" in
    "" | *[!0-9]*)
        echo "error: \`$1\` is not an issue number" >&2
        exit 2
        ;;
esac

body="$(gh issue view "$1" --json body --jq .body)" || {
    echo "error: could not read issue #$1 with gh" >&2
    exit 2
}

criteria="$(printf '%s\n' "${body}" | grep -E '^[[:space:]]*[-*] \[[ xX]\] ' || true)"
count="$(printf '%s' "${criteria}" | grep -c . || true)"

if ((count == 0)); then
    echo "error: #$1 has no acceptance criteria written as \`- [ ]\` items, so its size cannot be told" >&2
    exit 2
fi

# Each code span's text, then each `babylon <word>` or `just <word>` in it,
# the program as the last part of a path (`~/.local/bin/babylon hook`).
commands="$(printf '%s\n' "${criteria}" |
    grep -oE '`[^`]+`' |
    grep -oE '(^|[`/[:space:]])(babylon|just) [a-z][a-z0-9-]*' |
    sed -E 's/^[`/[:space:]]//' |
    grep -vxF "${IGNORED_COMMANDS}" |
    sort -u || true)"
named="$(printf '%s' "${commands}" | grep -c . || true)"
list="$(printf '%s' "${commands}" | sed 's/.*/`&`/' | paste -s -d ',' - | sed 's/,/, /g')"

summary="#$1 has ${count} acceptance criteria and names ${named} commands${list:+ (${list})}"
if ((count > MAX_CRITERIA || named > MAX_COMMANDS)); then
    echo "${summary}, over the limit of ${MAX_CRITERIA} criteria and ${MAX_COMMANDS} commands: split it into tickets one implementer can finish" >&2
    exit 1
fi
echo "${summary}: one implementer"
