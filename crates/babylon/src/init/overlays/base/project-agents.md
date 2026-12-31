# PROJECT_NAME

`PROJECT_GUIDE` says how to set the project up and what each `just` recipe does.

- Run `just check` before you call a change done. `just fmt` fixes the formatting.
- Give each commit a Conventional Commits title, and never credit an AI in it.
- Subagents may take a role of `docs/agents/roles.toml`. Use one for independent work, or where only the answer to a long search matters. Do the rest yourself.
- To change a role, edit that file and run `just agents`. Never edit the files it writes.
PROJECT_NOTES
