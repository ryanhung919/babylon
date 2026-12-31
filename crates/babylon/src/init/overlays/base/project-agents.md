# PROJECT_NAME

`PROJECT_GUIDE` says how to set the project up and what each `just` recipe does.

- Run `just check` before you call a change done. `just fmt` fixes the formatting.
- Give each commit a Conventional Commits title, and never credit an AI in it.
- Subagents may take a role: `scout` reads and reports on a cheap model, `implementer` makes one change in its own worktree, `reviewer` judges one. Use one for independent work, or where only the answer to a long search matters. Do the rest yourself.
- Those roles come from `docs/agents/roles.toml`. Edit that file and run `just agents`, never the files it writes.
PROJECT_NOTES
