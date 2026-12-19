#!/usr/bin/env bash
# Checks a commit message file, as lefthook's commit-msg hook passes it:
#
# - the first line is a Conventional Commit, `type(scope): subject` or
#   `type: subject`, with a type this repository uses. A merge is titled
#   `merge: ...`, never git's own "Merge branch ...".
# - no line credits an AI: no Co-Authored-By naming one, no "Generated
#   with" line.
#
# Subjects git writes itself, `fixup! `, `squash! `, `amend! `,
# `Revert "..."` and `Reapply "..."`, pass. Lines starting with `#` are
# git's comments and are ignored, and so is everything below the scissors
# line `git commit --verbose` adds.
#
# Usage: scripts/check-commit-msg.sh <message-file>
set -euo pipefail

types='build|chore|ci|docs|feat|fix|merge|perf|refactor|test'

if (( $# != 1 )) || [[ ! -r "$1" ]]; then
    echo "usage: $0 <message-file>" >&2
    exit 2
fi

fail() {
    printf 'commit-msg: %s\n' "$@" >&2
    exit 1
}

# The message as git will keep it: comments and the verbose diff dropped.
lines=()
while IFS= read -r line || [[ -n "${line}" ]]; do
    [[ "${line}" == '# ------------------------ >8 ------------------------' ]] && break
    [[ "${line}" == '#'* ]] && continue
    lines+=("${line}")
done < "$1"

subject=''
for line in ${lines[@]+"${lines[@]}"}; do
    if [[ "${line}" =~ [^[:space:]] ]]; then
        subject="${line}"
        break
    fi
done
[[ -n "${subject}" ]] || fail 'the message is empty'

conventional="^(${types})(\\([a-z0-9][a-z0-9._/-]*\\))?!?: [^[:space:]]"
git_written='^((fixup|squash|amend)! |(Revert|Reapply) ")'
git_merge='^Merge '
if [[ "${subject}" =~ ${git_merge} ]]; then
    fail "\"${subject}\" is git's own merge title." \
        "Title a merge 'merge: <what it brings in>', e.g. git merge --no-ff -m 'merge: ...'."
elif ! [[ "${subject}" =~ ${conventional} || "${subject}" =~ ${git_written} ]]; then
    fail "\"${subject}\" is not a Conventional Commit." \
        "Write 'type(scope): subject' or 'type: subject', with type one of: ${types//|/, }."
fi

# Names of AI tools and their makers, as whole words in any case.
ai='(claude|anthropic|openai|chatgpt|gpt(-?[0-9][a-z0-9.]*)?|codex|copilot|gemini|cursor|devin|aider|llm|ai)'
for line in ${lines[@]+"${lines[@]}"}; do
    lower="$(printf '%s' "${line}" | tr '[:upper:]' '[:lower:]')"
    if [[ "${lower}" =~ ^[[:space:]]*(co-authored-by|co-developed-by): ]] \
        && [[ "${lower}" =~ (^|[^[:alnum:]])${ai}([^[:alnum:]]|$) ]]; then
        fail "\"${line}\" credits an AI. Commits carry no AI attribution."
    fi
    if [[ "${lower}" =~ ^[[:space:]]*(assisted-by|generated-by|ai-assisted): ]] \
        || [[ "${lower}" =~ ^[^[:alnum:]]*generated[[:space:]]+(with|by)[[:space:]] ]] \
        || [[ "${lower}" =~ claude\.(com|ai)/(claude-)?code ]]; then
        fail "\"${line}\" credits an AI. Commits carry no AI attribution."
    fi
done
