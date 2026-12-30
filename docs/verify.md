# `babylon verify`

`babylon verify` runs a repository's own check and says in a few lines what came of it. When the same code already passed the same check with the same tools, it says that at once instead of running it again.

The check is the task named `check` in a justfile, a Makefile or `package.json`, in that order. Where there is none, or to run another, name it: `babylon verify -- uv run pytest`. `--minutes N` changes the limit of 60 minutes and `--json` prints one JSON document.

| What came of it | Exit code | Printed |
| --- | --- | --- |
| Passed | 0 | The check, the number of tests, the time and the log |
| Failed | 1 | Also up to 10 failing tests and the first error |
| Checked nothing: 0 tests, or no output at all | 1 | The same as a failure |
| Out of time | 1 | The same as a failure |

A pass stands for later calls, in every worktree of the repository, while all of this is the same:

- Every file that git does not ignore, committed or not, with its mode.
- The check, word for word, and its program.
- The versions of the tools that the repository's manifests call for, and of the system.
- The variables `CI`, `NODE_ENV`, `NODE_OPTIONS`, `PYTEST_ADDOPTS`, `PYTHONPATH`, `RUSTFLAGS`, `RUSTUP_TOOLCHAIN` and `UV_PYTHON`.

A failure, a run out of time and one that was interrupted are always run again. So is a pass when the code changed during the run, when a repository lies inside this one, or when git was told not to look at a file.

One check of a repository runs at a time. A second agent with the same code waits for the first and takes its result, even a failure.

It cannot see what else a check depends on: a file git ignores, such as `.env` or an installed package that differs from the lockfile, a service, or the time. To run it anyway, call the check itself.

The number of tests and the failing ones are read from the output of cargo test, cargo nextest, pytest, unittest, Vitest, Jest and Node's runner. With another runner it says that it found no number, and shows the first error or the last lines.

Results and logs are in `~/.local/state/babylon/checks/`, the newest 20 of each repository.
