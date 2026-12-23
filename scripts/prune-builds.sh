#!/usr/bin/env bash
# Removes the build folders of workspaces that are gone, `just prune-builds`,
# run at the start of `just check` and `just install` too.
#
# The Cargo configuration `just setup` writes (ADR 0014) gives every
# workspace, each worktree and scratch clone included, a build folder of its
# own under ~/.cargo/build/<xx>/<hash>, and nothing removes it with the
# workspace: 120 of them once filled the disk. Cargo records no workspace
# path there, so the recipes that build leave one, in a marker file
# (`--mark`, below).
#
# Under the folder the configuration's build-dir template resolves to, and
# only when that template ends in {workspace-path-hash}, this removes:
#   - each build folder whose marker names a workspace root that no longer
#     exists;
#   - each build folder with no marker that holds a build of this workspace's
#     crates and has not changed for PRUNE_AFTER_DAYS days (a build that
#     changes nothing leaves no trace, so "changed" is what can be seen).
# Never the current workspace's folder, never one that holds another
# project's build, never anything outside the base. It prints one line when
# it removed something and never fails: a recipe it runs in goes on.
#
# It also removes the scratch folders that killed or failed tests left in
# TMPDIR, once PRUNE_AFTER_DAYS days old.
#
# BABYLON_PRUNE_BASE and BABYLON_PRUNE_AFTER_DAYS replace the base and the
# age, for tests.
#
# `--mark` instead writes the marker into this workspace's build folder.
set -u

PRUNE_AFTER_DAYS="${BABYLON_PRUNE_AFTER_DAYS:-3}"
# The marker's name inside a build folder; it holds the workspace root,
# the checkout's folder.
MARKER=babylon-checkout
# Folders under <profile>/build/ that only a build of this workspace has:
# its three packages. A folder holding all three is this workspace's.
CRATES="babylon statusline babylon-shared"

warn() { echo "prune-builds: $*" >&2; }

# The value of KEY in `cargo metadata`'s single-line JSON output, or nothing.
# A value with an escape in it is refused rather than misread.
field() {
    local value
    value="$(printf '%s\n' "$2" | sed -n "s/.*\"$1\":\"\([^\"]*\)\".*/\1/p")"
    case "${value}" in *\\*) return ;; esac
    printf '%s' "${value}"
}

metadata="$(cargo metadata --format-version 1 --no-deps 2> /dev/null)" || {
    warn "cargo metadata failed, so no build folder was checked"
    exit 0
}
root="$(field workspace_root "${metadata}")"
current="$(field build_directory "${metadata}")"
[[ -n "${current}" ]] || current="$(field target_directory "${metadata}")"
if [[ -z "${root}" || -z "${current}" ]]; then
    warn "cargo metadata named no workspace or build folder, so no build folder was checked"
    exit 0
fi

if [[ "${1:-}" == "--mark" ]]; then
    mkdir -p "${current}" && printf '%s\n' "${root}" > "${current}/${MARKER}" ||
        warn "could not write ${current}/${MARKER}"
    exit 0
fi

# The scratch folders of tests that were killed or failed, by the names the
# tests give them, unused for as long. The age keeps those of a run in
# progress, and of a failed live case that has yet to be read.
leftovers=0
if [[ -n "${TMPDIR:-}" ]]; then
    while IFS= read -r -d '' folder; do
        [[ "${folder##*/}" =~ ^(babylon-(test|unit|shared|live-[a-z-]+)|statusline-(names|confinement|codex))-[0-9]+-[0-9]+$ ]] || continue
        # Some tests take a folder's permissions away, and a killed one
        # never gives them back.
        chmod u+rwx "${folder}"
        find "${folder}" -type d ! -perm -u+rwx -exec chmod u+rwx {} \; 2> /dev/null
        if rm -rf "${folder}"; then
            leftovers=$((leftovers + 1))
        else
            warn "could not remove ${folder}"
        fi
    done < <(find "${TMPDIR%/}/" -mindepth 1 -maxdepth 1 -type d -mmin "+$((PRUNE_AFTER_DAYS * 1440))" -print0 2> /dev/null)
fi
if ((leftovers > 0)); then
    echo "prune-builds: removed ${leftovers} old test $( ((leftovers == 1)) && echo folder || echo folders) from ${TMPDIR}"
fi

# The build-dir template Cargo uses here: the environment's first, then the
# configuration files from this folder up to the root, nearest first, then
# CARGO_HOME's. The first one found wins, as in Cargo.
template() {
    if [[ -n "${CARGO_BUILD_BUILD_DIR:-}" ]]; then
        printf '%s' "${CARGO_BUILD_BUILD_DIR}"
        return
    fi
    local dir="${PWD}"
    while :; do
        setting "${dir%/}/.cargo" && return
        [[ "${dir}" == / ]] && break
        dir="$(dirname "${dir}")"
    done
    setting "${CARGO_HOME:-${HOME}/.cargo}"
}

# Prints the build-dir that FOLDER's config (or legacy config) sets, and
# succeeds, when one does.
setting() {
    local file value
    for file in "$1/config" "$1/config.toml"; do
        [[ -f "${file}" ]] || continue
        value="$(sed -n -E "s/^[[:space:]]*(build\.)?build-dir[[:space:]]*=[[:space:]]*[\"']([^\"']*)[\"'].*/\2/p" "${file}" | head -n 1)"
        if [[ -n "${value}" ]]; then
            printf '%s' "${value}"
            return 0
        fi
    done
    return 1
}

case "$(template)" in
    */\{workspace-path-hash\} | */\{workspace-path-hash\}/) ;;
    *) exit 0 ;;
esac

is_hex() { case "$1" in "" | *[!0-9a-f]*) return 1 ;; esac }

# {workspace-path-hash} resolves to two folders, <xx>/<hash>. A build folder
# of any other shape is not one per checkout, whatever the template said, and
# the folder two above it is not a base to delete in.
if [[ -z "${BABYLON_PRUNE_BASE:-}" ]]; then
    shard="$(basename "$(dirname "${current}")")"
    is_hex "${shard}" && [[ ${#shard} -eq 2 ]] && is_hex "$(basename "${current}")" || exit 0
fi
base="${BABYLON_PRUNE_BASE:-$(dirname "$(dirname "${current}")")}"
[[ -d "${base}" ]] || exit 0
base="$(cd "${base}" && pwd -P)" || exit 0
current_real="$(cd "${current}" 2> /dev/null && pwd -P)" || current_real=""

# Whether FOLDER holds a build of all of this workspace's crates.
ours() {
    local crate found
    for crate in ${CRATES}; do
        found=""
        for found in "$1"/*/build/"${crate}"; do
            [[ -d "${found}" ]] && break
            found=""
        done
        [[ -n "${found}" ]] || return 1
    done
}

# Whether anything in FOLDER, to the depth a build writes at, changed within
# the age.
recent() {
    [[ -n "$(find "$1" -maxdepth 3 -mmin "-$((PRUNE_AFTER_DAYS * 1440))" 2> /dev/null | head -n 1)" ]]
}

count=0
freed=0
for folder in "${base}"/*/*; do
    [[ -d "${folder}" && ! -L "${folder}" ]] || continue
    is_hex "$(basename "$(dirname "${folder}")")" && is_hex "$(basename "${folder}")" || continue
    # Through a symlinked <xx> folder the path would lead out of the base.
    real="$(cd "${folder}" 2> /dev/null && pwd -P)" || continue
    [[ "${real}" == "${base}/$(basename "$(dirname "${folder}")")/$(basename "${folder}")" ]] || continue
    [[ "${folder}" == "${current_real}" ]] && continue
    if [[ -f "${folder}/${MARKER}" ]]; then
        owner="$(head -n 1 "${folder}/${MARKER}")"
        case "${owner}" in *[[:cntrl:]]*) continue ;; /*) ;; *) continue ;; esac
        [[ -e "${owner}" ]] && continue
    else
        ours "${folder}" || continue
        recent "${folder}" && continue
    fi
    size="$(du -sk "${folder}" 2> /dev/null | cut -f 1)"
    if rm -rf "${folder}"; then
        count=$((count + 1))
        freed=$((freed + ${size:-0}))
        rmdir "$(dirname "${folder}")" 2> /dev/null
    else
        warn "could not remove ${folder}"
    fi
done

if ((count > 0)); then
    awk -v count="${count}" -v kb="${freed}" 'BEGIN {
        noun = count == 1 ? "build folder" : "build folders"
        if (kb >= 1048576) size = sprintf("%.1f GB", kb / 1048576)
        else size = sprintf("%d MB", int(kb / 1024 + 0.5))
        printf "prune-builds: removed %d %s of removed or unused checkouts, freeing %s\n", count, noun, size
    }'
fi
exit 0
