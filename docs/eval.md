# `babylon eval`

`babylon eval` has an agent do a closed ticket again, from the state before the real fix, and judges the result with the tests that came with that fix. It tells whether a setup (model, effort, rules) can do real work of yours, and at what cost.

```sh
babylon eval evals/babylon-69.toml --check                                    # costs nothing
babylon eval evals/babylon-69.toml --model claude-opus-5-6 --effort high
```

`--rules FILE` adds to the repository's own instructions. A run stops after 30 minutes or 5 dollars; `--minutes` and `--dollars` change that. `--json` prints the whole report.

## The task file

```toml
project = "babylon"          # a project ID, as `babylon ls` lists it
ticket = 69                  # its issue on GitHub
fix = "83ba334"              # the commit or merge that fixed it
start = "f92c0fd"            # optional: the state before, else the fix's first parent
tests = ["crates/babylon/tests/scripts/commit_msg.rs"]   # files or folders
run = "cargo test --locked -p babylon --test scripts commit_msg"
```

Before any agent starts, `run` must fail on the starting state with the fix's `tests` put in, and pass on the fix. A ticket that does not is refused. Choose one whose tests check behaviour the ticket states: a test that calls a function by the name the real fix gave it fails every other good solution.

## What the agent can reach

| | |
| --- | --- |
| Clone | The starting state and its history, with no remote. A ticket is refused when the fix, or one of its tests, is already in that history. |
| Files | The agent's commands and the hidden tests write only to a temporary folder of the run. They read nothing else in your home, in temporary folders or on other disks, except the downloads of Cargo and rustup. |
| Network | This machine alone. A server or proxy you have running on localhost can be reached. |
| Other programs | They cannot signal yours, open your terminal, start an app or change a preference. |
| Ticket | Title and body, read with `gh` before the run. Comments are left out, since they tell how it was fixed. |
| Settings | None of yours: no hooks, skills, `CLAUDE.md` or MCP servers. The repository's own instructions are given in the system prompt. |

The agent's commands and the tests are held by the same macOS sandbox (`sandbox-exec`), and the agent's file tools by Claude Code's `--restricted`. Claude Code itself runs with your login, and writes its usual files to `~/.claude`. It works on macOS only, for Claude Code only, and for projects whose tests run offline with what Cargo and rustup have downloaded.

## The result

| Outcome | Meaning |
| --- | --- |
| `passed`, `failed` | The hidden tests' verdict on what the agent left in the worktree. Its own version of those tests is replaced first. `note` says when something else was wrong, such as tests that did not end. |
| `cost_limit`, `time_limit` | The run was stopped, so it is not judged. A run stopped for its time has no known cost. |

An agent that could not work, because a login expired for example, is an error and leaves no result.

Each run has a folder in `~/.local/state/babylon/evals/`: `result.json` with the setup, the commits and the versions of the agent and of Babylon, what the agent was told, its transcript, its change as a patch, and what the tests printed. They are yours to delete.

Ctrl-C stops Babylon but not an agent it has started, which goes on until its cost limit. When a run ends, every program whose current folder is in the run's is stopped; one that moved elsewhere goes on, still in the sandbox. Ctrl-C also leaves the run's temporary folder, `babylon-eval-…` in `$TMPDIR`, which macOS clears in time.
