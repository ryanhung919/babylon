# Babylon

 

### Issue tracker

Issues live in GitHub Issues for `ryanhung919/babylon` (via `gh`). See `docs/agents/issue-tracker.md`.

### Triage labels

Default five-label vocabulary (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: root `GLOSSARY.md` + `docs/adr/`. See `docs/agents/domain.md`.

## Finding code

This repo is indexed by CodeGraph: the `codegraph_explore` MCP tool, or the `codegraph` command where you have no MCP tools. Use the cheapest lookup that answers the question.

- A function or type you can name: `codegraph_explore` with that one exact name, a few hundred tokens. A name that does not exist costs as much as a broad question.
- The same by command: `codegraph sync -q`, then `codegraph node <name> --file <path>`, or `codegraph callers <name>`. Only the MCP server updates the index after an edit.
- In a worktree, index it once with `codegraph init .` and pass its path as `projectPath`; the MCP tool otherwise answers from the main checkout.
- Text, settings, docs, or a name you half know: grep.
- An area you don't know, where you would otherwise read several whole files: `codegraph_explore` with their names, once. Name symbols; a plain question often misses some. It costs about 6,000 tokens.
- To edit, read the lines around the change. Read a whole file only when you need most of it, and only once.

## Orchestrating a spec

Running implement-spec, or delegating slices to subagents: read `docs/agents/orchestrator.md`.  
Pick up only `ready-for-agent` tickets.


