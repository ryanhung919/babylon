# `babylon verify`

`babylon verify` runs a repository's own check and says in a few lines what came of it. When the same code already passed the same check with the same tools, it says that at once instead of running it again.

The check is the task named `check` in a justfile, a Makefile or `package.json`, in that order. It runs from the repository's top folder. Where there is none, or to run another, name it: `babylon verify -- uv run pytest`. That one runs in the folder you are in. `--minutes N` changes the limit of 60 minutes and `--json` prints one JSON document.

| What came of it | Exit code | Printed |
| --- | --- | --- |
| Passed | 0 | The check, the number of tests, the time and the log |
| Failed | 1 | Also up to 10 failing tests and the first error |
| Checked nothing: 0 tests, all of them skipped, or no output at all | 1 | The same as a failure |
| Out of time | 1 | The same as a failure |

A pass stands for later calls, in every worktree of the repository, while all of this is the same:

- Every file that git does not ignore, committed or not: its name, mode and content as they are on the disk. A link to a file outside counts with that file's content.
- The check, word for word, its folder and its program.
- The common compilers, interpreters, package managers and task runners on your `PATH`, a Python project's own `.venv/bin/python`, and the system's version.
- The environment, but for variables of a terminal or an agent's session, and `PATH` itself.

A failure, a run out of time and one that was interrupted are always run again. So is a pass when a file was written during the run, even if it was changed back, and when something cannot be looked at: a repository or submodule inside this one, a link to a folder outside, or an unreadable file.

One check of a repository runs at a time. A second agent with the same code waits for the first and takes its result, even a failure. When `babylon verify` is stopped, by Ctrl-C or by the agent that called it, the check is stopped too.

It cannot see what else a check depends on:

- What git ignores, such as `.env`, or an installed package that differs from the lockfile.
- Another tool than those above, a service, the network or the time.
- The commit history, and a name that only changed its capitals where git takes no notice of them.

To run it anyway, call the check itself.

The number of tests and the failing ones are read from the output of cargo test, cargo nextest, pytest, unittest, Vitest, Jest and Node's runner. Go's packages count as tests that ran, without a number. With another runner it says that it found no number, and shows the first error or the last lines, as the check printed them.

Results and logs are in `~/.local/state/babylon/checks/`, the newest 20 of each repository.
