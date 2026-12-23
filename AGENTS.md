# Babylon

 

### Issue tracker

Issues live in GitHub Issues for `ryanhung919/babylon` (via `gh`). See `docs/agents/issue-tracker.md`.

### Triage labels

Default five-label vocabulary (`needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`). See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: root `GLOSSARY.md` + `docs/adr/`. See `docs/agents/domain.md`.

## Finding code

This repo is indexed by CodeGraph, a command line tool. Nothing updates the index by itself: run `codegraph sync -q` (under a second) before a lookup that follows an edit, a commit or a merge. Use the cheapest lookup that answers the question.

- A function or type you can name: `codegraph node <name> --file <path>`.
- Who calls it: `codegraph callers <name>`.
- Text, settings, docs, or a name you half know: grep.
- An area you don't know, where you would otherwise read several whole files: `codegraph explore "<names>"`, once. Name symbols; a plain question often misses some. It costs about 5,000 tokens.
- To edit, read the lines around the change. Read a whole file only when you need most of it, and only once.

## Orchestrating a spec

Running implement-spec, or delegating slices to subagents: read `docs/agents/orchestrator.md`.  
Pick up only `ready-for-agent` tickets.


