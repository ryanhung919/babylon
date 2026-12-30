#!/usr/bin/env bash
# Fails when a tracked file under crates/ uses a term GLOSSARY.md says to
# avoid, naming the file, the line, the term and the glossary term to use
# instead. Run it through `just lint`.
#
# The avoided terms are read from GLOSSARY.md itself: every `_Avoid_:` line,
# paired with the `**Term**:` above it (its definition may follow on the
# same line), with backticks, asterisks and surrounding quotes dropped. A term added to the glossary is
# checked from then on without changing this script. A match is the whole
# phrase, whatever its case.
#
# Written for the bash 3.2 and awk macOS ship, and to start few processes:
# one awk reads the glossary, one git grep searches, one awk reports.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

glossary=GLOSSARY.md

# Avoided terms that are also ordinary words with another honest meaning in
# this code. Each entry is the avoided term, a pattern for the uses that are
# allowed (an awk extended regular expression, matched with case; `.*`
# allows every use) and the reason. Allowed uses are removed from a line
# before the term is looked for, so another use on the same line is caught.
exemptions=''
exempt() {
    exemptions+="$1"$'\t'"$2"$'\n'
}
# The reason is the third argument: it is documentation, not used.
exempt 'Babylon hook' '`babylon hook[^`]*`|/babylon hook|^babylon hook:|"babylon hook[ :"]|babylon hook"' \
    'the `babylon hook` command as code: in backticks, at the end of a path, as the prefix of its messages on stderr, and at the start or end of a string literal (a command line, or a message about the command). Elsewhere the phrase is prose, in either case, and is caught'
exempt 'Workspace' 'workspace-write|workspace = true|"workspace"|"Workspace"|":workspace"|workspace\.[a-z_]+|\.workspace|\{workspace-path-hash\}|--workspace|--ignore-workspace|--no-workspace' \
    "Cargo's workspace inheritance in Cargo.toml, its build-dir placeholder {workspace-path-hash} and its --workspace option, the package managers' own flags (Yarn's --ignore-workspace-root-check, uv's --no-workspace), and the providers' own telemetry fields: Claude Code's and Codex's \`workspace\` objects and Codex's \"Workspace\" permission profile, and its \`workspace-write\` sandbox mode"
exempt 'Reset' '[Rr]eset times?|--reset-author|"reset", "--|git reset --soft' \
    "a quota's reset time in the statusline, the providers' \`resets_at\`, and Git's flag and command"
exempt 'Self-update' '"self-update"|yarn self-update|--no-self-update' \
    "pnpm's and Yarn's command of that name, in the rule table of command policy, and rustup's flag"
exempt 'Maintenance' 'maintenance\.auto|\[maintenance\]' "Git's setting of that name"
exempt 'Built-in' "Rust's built-in test library" "what cargo says of the name \`test\`, which it refuses"
exempt 'Template' '--template' \
    "Git's flag of that name, in the Git conduct rules, and create-vite's, in commands that agents write"
exempt 'home' '.*' 'the home directory and $HOME, which every path is built from'
exempt 'read' '.*' 'reading files and standard input'
exempt 'session' '.*' "a Claude Code session, the provider's own word, as in SessionStart"
exempt 'Context' '.*' "a model's context window, Claude Code's additionalContext, and the doctor's check context"
exempt 'scope' '.*' "std::thread::scope, and an operation being in or out of Babylon's concern"
exempt 'Agent' '.*' 'the coding agent the owner runs, which the glossary itself calls an agent'
exempt 'Block' '.*' "Claude Code's \"block\" exit status and onFailure value, and a [[project]] block"
exempt 'Load' '.*' 'Projects::load and Resolver::load, atomic loads and the load on the machine'
exempt 'Success' '.*' 'ExitCode::SUCCESS and ExitStatus::success'
exempt 'manifest' '.*' "a package manifest (Cargo.toml, package.json, pyproject.toml), as the glossary's Greenfield directory uses the word"
exempt 'index' '.*' 'indexes into lists, and index.js in test paths'
exempt 'Generation' '.*' 'the numbered registry versions a snapshot test writes'
exempt 'vendor' '.*' 'vendor/ folders in test paths'
exempt 'rules' '.*' 'the rules of the shell, of a file format and of safe editing'
exempt 'restore' '.*' 'restoring a file or a permission mode'
exempt 'Guard' '.*' "a Drop guard, and other tools' hook commands in test fixtures"
exempt 'Sent' '.*' 'bytes and signals sent between processes'
exempt 'partial' '.*' 'a partly written line or snapshot'
exempt 'loaded' '.*' 'a busy machine, and settings Claude Code loads'
exempt 'Plugin' '.*' "Claude Code plugins in the owner's settings fixture"
exempt 'parser' '.*' "a file format's parser, such as the toml crate's"

# The phrases to look for, one per line: phrase, glossary term and allowed
# pattern (empty if none), separated by tabs. An avoided phrase that is
# itself a glossary term (Clear says to avoid "Compaction") names that term
# wherever it appears, so it is not looked for; neither is one every use of
# which is allowed.
table="$(
    awk -F '\t' '
        FNR == NR { allowed[tolower($1)] = $2; next }
        /^\*\*[^*]+\*\*:/ {
            term = $0
            sub(/^\*\*/, "", term)
            sub(/\*\*:.*$/, "", term)
            defined[tolower(term)] = 1
            terms++
            next
        }
        /^_Avoid_:/ {
            avoids++
            line = $0
            sub(/^_Avoid_:/, "", line)
            count = split(line, phrases, ",")
            for (i = 1; i <= count; i++) {
                phrase = phrases[i]
                gsub(/[`*]/, "", phrase)
                # Spaces, a closing full stop and the quotes around the
                # phrase, straight or curly (as octal bytes), in any order.
                do {
                    before = phrase
                    gsub(/^[[:space:]]+|[[:space:].]+$/, "", phrase)
                    sub("^(\"|\047|\342\200\234|\342\200\230)", "", phrase)
                    sub("(\"|\047|\342\200\235|\342\200\231)$", "", phrase)
                } while (phrase != before)
                if (phrase != "") { avoid[++n] = phrase; of[n] = term }
            }
        }
        END {
            if (terms == 0) { print "error: found no terms in GLOSSARY.md" > "/dev/stderr"; exit 1 }
            if (avoids == 0) { print "error: found no _Avoid_: lines in GLOSSARY.md" > "/dev/stderr"; exit 1 }
            for (i = 1; i <= n; i++) {
                key = tolower(avoid[i])
                if (key in defined || allowed[key] == ".*") continue
                print avoid[i] "\t" of[i] "\t" allowed[key]
            }
        }
    ' <(printf '%s' "${exemptions}") "${glossary}"
)"
[[ -n "${table}" ]] || exit 0

patterns=()
while IFS=$'\t' read -r phrase _; do
    patterns+=(-e "${phrase}")
done <<< "${table}"

# git grep exits 1 when nothing matches, and 128 or more when it fails:
# only the first means the files are clean.
status=0
# Recorded telemetry spells the providers' own field names, which are not
# Babylon's words.
hits="$(git grep -n -I -i -w -F "${patterns[@]}" -- crates/ ':!crates/*/tests/fixtures/**')" || status=$?
if (( status > 1 )); then
    echo "error: git grep failed (exit ${status})" >&2
    exit 1
fi
[[ -n "${hits}" ]] || exit 0

# A git grep line matches at least one phrase; this finds which, as a whole
# phrase in any case, once the allowed uses are removed.
report="$(
    awk '
        FNR == NR {
            split($0, field, "\t")
            phrase[++n] = tolower(field[1]); term[n] = field[2]; allowed[n] = field[3]
            shown[n] = field[1]
            next
        }
        function word(c) { return c ~ /[[:alnum:]_]/ }
        {
            colon = index($0, ":"); file = substr($0, 1, colon - 1); rest = substr($0, colon + 1)
            colon = index(rest, ":"); number = substr(rest, 1, colon - 1); text = substr(rest, colon + 1)
            for (i = 1; i <= n; i++) {
                line = text
                if (allowed[i] != "") gsub(allowed[i], "", line)
                line = tolower(line)
                from = 1
                while ((at = index(substr(line, from), phrase[i])) > 0) {
                    start = from + at - 1
                    end = start + length(phrase[i])
                    if (!word(substr(line, start - 1, 1)) && !word(substr(line, end, 1))) {
                        print "  " file ":" number ": \"" shown[i] "\": use \"" term[i] "\""
                        break
                    }
                    from = start + 1
                }
            }
        }
    ' <(printf '%s\n' "${table}") <(printf '%s\n' "${hits}")
)"

if [[ -n "${report}" ]]; then
    echo "error: these lines use terms ${glossary} says to avoid:" >&2
    printf '%s\n' "${report}" >&2
    echo "Use the glossary term instead. If the word has another honest meaning here, add it to the exemptions in scripts/check-glossary.sh with the reason." >&2
    exit 1
fi
