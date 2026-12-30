# `babylon spend`

`babylon spend` shows where the usage of your Claude Code agents went over the last 30 days: by project, agent type, model and kind of step. `--days N` changes the period and `--json` prints one JSON document.

It only reads `~/.claude/projects/`, and writes and sends nothing. Codex sessions are not counted.

| Figure | What it means |
| --- | --- |
| Cost | What the API would charge for the tokens, at the prices in `crates/babylon/src/provider/claude/prices.rs`. A subscription is not billed that way: read it as a share of your usage. Searches and other charges that are not tokens are left out. |
| Project | The project of the folder the agent worked in. A folder in no project, such as a scratch clone or a removed worktree, counts for the project its session started in. |
| Step | What a response did, by the tools it called. One that did several things is the last of: reply, read or search, other command, wait, delegate, build or test, edit. |
| Expired prompt cache | An agent waited longer than its cache is kept (five minutes for a subagent, an hour for a main session), so most of its prompt was written again. The cost is what writing took above reading, and nothing for a model without a price. |
| Starting prompt | The size of an agent's first request, before it has done anything. |

A model Babylon has no price for is named and left out of the cost. When prices change, edit that one table.
