#!/usr/bin/env bash
# Writes the role files a new project is given, from their catalog in the base
# overlay, with the generator the project gets. `--check` only compares.
set -euo pipefail
cd "$(dirname "$0")/.."

agents=crates/babylon/src/init/overlays/base/agents
project="$(mktemp -d)"
trap 'rm -rf "${project}"' EXIT
mkdir -p "${project}/scripts" "${project}/docs/agents"
cp scripts/sync_agents.py "${project}/scripts/"
cp "${agents}/roles.toml" "${project}/docs/agents/"
uv run --quiet "${project}/scripts/sync_agents.py"

status=0
for provider in claude codex; do
    if [[ "${1:-}" == --check ]]; then
        diff -r "${agents}/${provider}" "${project}/.${provider}/agents" || status=1
    else
        rm -rf "${agents:?}/${provider}"
        cp -R "${project}/.${provider}/agents" "${agents}/${provider}"
    fi
done
if (( status )); then
    echo "error: run scripts/scaffold-roles.sh" >&2
fi
exit "${status}"
