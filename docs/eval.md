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

A fix often tests more than its ticket asked for. Tests written from the ticket alone can take their place, in files beside the task file:

```toml
run = "cargo test --locked -p babylon --test replay"

[own_tests]
"crates/babylon/tests/replay.rs" = "babylon-72.rs"      # its place in the repository, and the file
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

The agent's commands and the tests are held by the same macOS sandbox (`sandbox-exec`), and the agent's file tools by Claude Code's `--restricted`. Claude Code itself runs with your login, and writes its usual files to `~/.claude`. It refuses an edit of files it holds for sensitive, such as `lefthook.yml`, as nobody can approve one: leave out a ticket that needs it. It works on macOS only, for Claude Code only, and for projects whose tests run offline with what Cargo and rustup have downloaded.

## The result

| Outcome | Meaning |
| --- | --- |
| `passed`, `failed` | The hidden tests' verdict on what the agent left in the worktree. Its own version of those tests is replaced first. `note` says when something else was wrong, such as tests that did not end. |
| `cost_limit`, `time_limit` | The run was stopped, so it is not judged. A run stopped for its time has no known cost. |

An agent that could not work, because a login expired for example, is an error and leaves no result.

Each run has a folder in `~/.local/state/babylon/evals/`: `result.json` with the setup, the commits and the versions of the agent and of Babylon, what the agent was told, its transcript, its change as a patch, and what the tests printed. They are yours to delete.

Ctrl-C stops the agent too, but not a program that it put in a process group of its own. When a run ends, every program whose current folder is in the run's is stopped; one that moved elsewhere goes on, still in the sandbox. Ctrl-C leaves the run's temporary folder, `babylon-eval-…` in `$TMPDIR`, which macOS clears in time.

# `babylon compare`

`babylon compare` runs two setups over the same tickets and says whether to keep the second one, the candidate.

```sh
babylon compare trial.toml                       # what it would run and cost; starts nothing
babylon compare trial.toml --total 60            # while you tune the candidate
babylon compare trial.toml --total 120 --final   # to decide
```

```toml
# trial.toml
tickets = "evals/tickets.toml"

[baseline]
model = "claude-opus-5-6"
effort = "high"

[candidate]
model = "claude-opus-5-6"
effort = "medium"
rules = "shorter.md"         # optional; paths start from this file's folder
```

The file with the tickets lists task files under `tickets`, and under `held_out` those that only `--final` runs, so that a candidate cannot be tuned to them.

Each ticket is run 3 times with each setup (`--runs`), 2 runs at once (`--at-once`), and the setups take turns. `--total` is in dollars and holds for the whole comparison, not for one call: no run starts that could pass it if it used its whole limit (`--dollars`, 5 unless given). A run can end a little over its own limit, by the answer it was giving.

Every run that ends is noted, so the same command goes on where it stopped and does not make it again. One that ended in an error, such as an expired login, is not noted: it is made again and its cost is not counted. The task files and rules are read once, at the start; when one was changed since the last call, its runs start afresh, as they do for another setup or limit. A set can have up to 20 tickets.

| Verdict | When |
| --- | --- |
| Keep | `--final`, every run made and judged, no lost ticket, a cost that is lower by more than chance, and also lower for all tickets together and for each run that passed |
| Reject | Fewer passes by more than chance, or a higher cost by more than chance and no ticket gained |
| Inconclusive | Anything else, always when both setups are the same |

A ticket is lost when most baseline runs passed and most candidate runs failed. "More than chance" is a sign-flip test over the tickets: if the setups were alike, each ticket's difference could as well point the other way, and a sum this large has to come up in at most 1 of 20 such cases. It takes at least 5 tickets to show anything. One comparison in 20 of equal setups can still seem cheaper, so do not repeat a trial, or raise `--runs`, until it says "keep".
