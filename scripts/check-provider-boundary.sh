#!/usr/bin/env bash
# Fails when a tracked Rust file under crates/babylon/src/ outside provider/
# names a provider's module, when one under crates/babylon/src/install/
# names a provider at all, or when one in the resolver core names
# `Provider` or a provider, naming the file and the line. Run it through
# `just lint`.
#
# The first check: a provider's module.
#
# Everything that knows one provider's formats, files or programs is under
# crates/babylon/src/provider/<name>/, and the rest of `babylon` reaches it
# only through `Provider` (ADR 0021). The modules are private, so the
# compiler refuses such a line too; this check says the same thing sooner
# and names the rule, and it still holds if a module is made `pub`.
#
# The providers are read from the folders under provider/, so one added
# there is checked from then on without changing this script. provider.rs
# is the boundary: it declares the modules, and is the one file left out.
#
# A line is reported when it has, for a provider module `name`:
#   - a path through the boundary:        provider::name
#   - a path that starts at the module:   name::item
#     (not other_crate::name::item, which is another crate's module)
#   - the module in a `use` list:         provider::{Parsed, name}
#     on one line or spread over several
# Comments are checked like code: prose names the folder, provider/name/.
#
# What it does not catch, because it reads lines and not meaning:
#   - a module reached under another name:  use provider::name as other;
#     then other::item, where only the first line is reported
#   - an item re-exported from provider.rs:  pub use name::Item; there,
#     then provider::Item anywhere, which names no module at all
# The private modules are what stops those. An alias needs the path it
# renames, which the compiler refuses outside provider.rs, and a re-export
# is a line in provider.rs, the one file where the boundary is decided and
# reviewed.
#
# A folder under provider/ that the providers share (hook_entries) is read
# as one more module name. Nothing outside provider/ may name it either.
#
# The second check: a provider in install/.
#
# `babylon install` and `babylon uninstall` take every provider in a loop
# over `Provider::ALL`, so that adding a provider changes nothing under
# install/. What differs between providers there is data or a `Provider`
# method: its state file names, its not-installed line, its title. The
# compiler allows `Provider::Codex` anywhere, so only this check keeps a
# `match` on the provider, or a field for one, out of that folder.
#
# The providers are read from the variants of `pub enum Provider` in
# provider.rs, so one added there is checked from then on. A line is
# reported when it has, for a variant `Name`:
#   - the variant:                     Provider::Name
#   - its name in snake case and `_`:  name_backup, the start of a field,
#     variable or function made for that one provider
# Comments are checked like code.
#
# Test code may name a provider: a test says which one it is about. Test
# code is everything from a `#[cfg(test)]` at the start of a line to the
# end of its file, and every file named tests.rs.
#
# What it does not catch:
#   - a provider told apart by its data:  provider.name() == "codex"
#   - `use Provider::*;` or an alias, then the bare variant
#   - a test module that is followed by more code, which is read as tests
#   - install.rs, the module's own file beside the folder
#
# The third check: a provider in the resolver core.
#
# The resolver core, crates/babylon/src/resolver.rs and everything under
# crates/babylon/src/resolver/, decides from events, capabilities and
# dialect descriptions, and never knows which provider it serves (ADR
# 0022). A line there is reported when it has:
#   - `Provider` as a word:                 Provider, Provider::ALL
#   - a provider module (claude, codex, ...) in any case, anywhere in
#     the line, inside an identifier too:   is_claude, CODEX_REFUSAL,
#                                           ClaudeCaps, CLAUDE_MD
# A provider module here is a folder under provider/ named for a variant of
# `pub enum Provider`, in snake case, as the second check reads them. A
# folder the providers share, such as hook_entries, names no provider, so
# the core may name it.
# There is no word boundary on a module's name, so a word that merely
# contains one is reported too; the core has no use for such a word.
# Comments and tests are checked like code: the core's prose names no
# provider either.
#
# What it does not catch: a provider told apart by its data, such as a
# namespace string compared with a literal that is not a provider's name.
#
# The second and third checks fail when they find no file to check: a
# folder renamed or moved would otherwise pass as a check of nothing.
#
# Written for the bash 3.2 and awk macOS ship.
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$repo_root"

source_root=crates/babylon/src
boundary="${source_root}/provider"

# The provider modules, joined for a regular expression: claude|codex.
names="$(
    git ls-files -- "${boundary}/*/*" |
        awk -F / -v depth="$(awk -F / '{ print NF }' <<<"${boundary}")" '
            !seen[$(depth + 1)]++ { printf "%s%s", (count++ ? "|" : ""), $(depth + 1) }
        '
)"
if [[ -z "${names}" ]]; then
    echo "error: no provider module found under ${boundary}/, so the provider boundary cannot be checked" >&2
    exit 1
fi

# Prints each offending line. A function, called as `$(violations)`: bash
# 3.2 misreads quotes and `)` in comments and `case` patterns written
# directly inside `$( )`.
violations() {
    # A pipe, not `< <(git ls-files ...)`: with pipefail a failing git fails
    # the script, where a process substitution's failure goes unseen.
    git ls-files -- "${source_root}/*.rs" | {
        files=()
        while IFS= read -r file; do
            case "${file}" in
            "${boundary}"/* | "${boundary}.rs") continue ;;
            esac
            # A tracked file deleted in the working tree has nothing to check.
            [[ -f "${file}" ]] || continue
            files+=("${file}")
        done
        (( ${#files[@]} > 0 )) || return 0
        awk -v names="${names}" '
            BEGIN {
                word = "[A-Za-z0-9_]"
                through = "provider::(" names ")([^A-Za-z0-9_]|$)"
                from = "(^|[^A-Za-z0-9_:])(" names ")::"
                listed = "(^|[^A-Za-z0-9_:])(" names ")([^A-Za-z0-9_]|$)"
            }
            FNR == 1 { depth = 0 }
            {
                hit = ($0 ~ through) || ($0 ~ from)
                # A `provider::{ ... }` list: `depth` counts its open braces,
                # and carries over to the next line while it is open.
                rest = $0
                if (depth == 0) {
                    start = index(rest, "provider::{")
                    if (start > 0) {
                        rest = substr(rest, start + length("provider::{"))
                        depth = 1
                    } else {
                        rest = ""
                    }
                }
                inside = ""
                for (i = 1; depth > 0 && i <= length(rest); i++) {
                    c = substr(rest, i, 1)
                    if (c == "{") depth++
                    else if (c == "}") depth--
                    else if (c == ";") depth = 0
                    if (depth > 0) inside = inside c
                }
                if (inside ~ listed) hit = 1
                if (hit) printf "  %s:%d: %s\n", FILENAME, FNR, $0
            }
        ' "${files[@]}"
    }
}

found="$(violations)"

if [[ -n "${found}" ]]; then
    echo "error: these lines name a provider's module outside ${boundary}/:" >&2
    printf '%s\n' "${found}" >&2
    echo "Provider-specific code goes under ${boundary}/<name>/, and the rest of babylon reaches it through \`Provider\` in ${boundary}.rs (ADR 0021)." >&2
    exit 1
fi

# The second check: no provider is named under install/.
install="${source_root}/install"

# The variants of `Provider`, joined for a regular expression: Claude|Codex.
variants="$(
    awk '
        /^pub enum Provider \{/ { inside = 1; next }
        inside && /^\}/ { exit }
        inside && /^[[:space:]]+[A-Z][A-Za-z0-9]*,/ {
            gsub(/[[:space:],]/, "")
            printf "%s%s", (count++ ? "|" : ""), $0
        }
    ' "${boundary}.rs"
)"
if [[ -z "${variants}" ]]; then
    echo "error: no variant of \`pub enum Provider\` found in ${boundary}.rs, so ${install}/ cannot be checked for a provider's name" >&2
    exit 1
fi

# Prints each offending line of the tracked files under install/.
named_in_install() {
    git ls-files -- "${install}/*.rs" | {
        files=()
        while IFS= read -r file; do
            case "${file}" in
            */tests.rs) continue ;;
            esac
            [[ -f "${file}" ]] || continue
            files+=("${file}")
        done
        # No file means the folder moved, and a check of nothing passes.
        if (( ${#files[@]} == 0 )); then
            echo "error: no tracked Rust file found under ${install}/, so it cannot be checked for a provider's name" >&2
            return 1
        fi
        awk -v variants="${variants}" '
            BEGIN {
                # Each variant in snake case: OpenCode becomes open_code.
                count = split(variants, variant, "|")
                for (v = 1; v <= count; v++) {
                    snake = ""
                    for (i = 1; i <= length(variant[v]); i++) {
                        c = substr(variant[v], i, 1)
                        if (c ~ /[A-Z]/ && i > 1) snake = snake "_"
                        snake = snake tolower(c)
                    }
                    snakes = snakes (v > 1 ? "|" : "") snake
                }
                named = "Provider::(" variants ")([^A-Za-z0-9_]|$)"
                prefixed = "(" snakes ")_"
            }
            FNR == 1 { tests = 0 }
            /^#\[cfg\(test\)\]/ { tests = 1 }
            !tests && ($0 ~ named || $0 ~ prefixed) {
                printf "  %s:%d: %s\n", FILENAME, FNR, $0
            }
        ' "${files[@]}"
    }
}

found="$(named_in_install)" || exit 1

if [[ -n "${found}" ]]; then
    echo "error: these lines name a provider under ${install}/:" >&2
    printf '%s\n' "${found}" >&2
    echo "Install and uninstall take every provider in a loop over \`Provider::ALL\`. What differs between providers is data or a method of \`Provider\` in ${boundary}.rs (ADR 0021)." >&2
    exit 1
fi

# The third check: no provider is named in the resolver core.
core="${source_root}/resolver"

# The provider modules: the folders under provider/ named for a variant of
# `Provider`, in snake case, joined for a regular expression: claude|codex.
# A variant with no such folder fails the check: its module would go
# unchecked, so the core could name it and pass.
provider_modules="$(
    awk -v names="${names}" -v variants="${variants}" -v boundary="${boundary}" '
        BEGIN {
            count = split(names, folder, "|")
            for (f = 1; f <= count; f++) is_folder[folder[f]] = 1
            count = split(variants, variant, "|")
            for (v = 1; v <= count; v++) {
                snake = ""
                for (i = 1; i <= length(variant[v]); i++) {
                    c = substr(variant[v], i, 1)
                    if (c ~ /[A-Z]/ && i > 1) snake = snake "_"
                    snake = snake tolower(c)
                }
                if (snake in is_folder) {
                    printf "%s%s", (found++ ? "|" : ""), snake
                } else {
                    printf "error: `Provider::%s` has no module folder %s/%s/, so the resolver core cannot be checked for its name; name the folder for the variant in snake case\n", variant[v], boundary, snake > "/dev/stderr"
                    missing = 1
                }
            }
            exit missing
        }
    '
)" || exit 1
if [[ -z "${provider_modules}" ]]; then
    echo "error: no folder under ${boundary}/ is named for a variant of \`Provider\`, so the resolver core cannot be checked for a provider's name" >&2
    exit 1
fi

# Prints each offending line of the tracked files of the core.
named_in_core() {
    git ls-files -- "${core}.rs" "${core}/*.rs" | {
        files=()
        while IFS= read -r file; do
            [[ -f "${file}" ]] || continue
            files+=("${file}")
        done
        if (( ${#files[@]} == 0 )); then
            echo "error: no tracked Rust file found in the resolver core, ${core}.rs or ${core}/, so it cannot be checked for a provider's name" >&2
            return 1
        fi
        awk -v names="${provider_modules}" '
            {
                line = tolower($0)
                # `Provider` the type, as a word; a provider module in any
                # case, anywhere in the line, inside an identifier too.
                if ($0 ~ /(^|[^A-Za-z0-9_])Provider([^A-Za-z0-9_]|$)/ || line ~ ("(" names ")")) {
                    printf "  %s:%d: %s\n", FILENAME, FNR, $0
                }
            }
        ' "${files[@]}"
    }
}

found="$(named_in_core)" || exit 1

if [[ -n "${found}" ]]; then
    echo "error: these lines name a provider in the resolver core, ${core}/:" >&2
    printf '%s\n' "${found}" >&2
    echo "The core decides from events, capabilities and dialect descriptions, never from which provider it serves. Provider-specific values go in the adapter's declaration under ${boundary}/<name>/ (ADR 0022)." >&2
    exit 1
fi
