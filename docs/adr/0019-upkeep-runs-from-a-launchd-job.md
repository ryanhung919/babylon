---
status: accepted
---
# Upkeep runs by itself, from a launchd job

Two things make an installed Babylon go stale without anyone touching it: Claude Code updates itself, and the checkout moves on from the commit the installed build was made from. Until now each asked for a command (`just live`, `just install`), which contradicts ADR 0016: a step the owner has to remember is a step that is skipped. `babylon upkeep` now does that work, started by a macOS launchd job that `babylon install` writes and `babylon uninstall` removes.

Upkeep verifies; it never installs. Installing changes the program that guards every tool call, so it stays the last step of the work that changed Babylon (ADR 0016), behind the checks `just install` runs.

## Consequences

- **What upkeep verifies is a pair:** the installed release and the Claude Code version. When either changes, upkeep runs the live suite and records the result. A pair that passed is not run again.
- **It verifies the installed commit, not the working tree.** The checkout may sit on another branch or hold unfinished work, so upkeep clones the commit the install record names into a folder of its own and runs the suite there. A release built from uncommitted changes is therefore verified as its commit; `just install` is run from committed work.
- **The verified version is machine state.** It lives in the upkeep record under `~/.local/state/babylon/`, not in a tracked file: "the suite passed here" is a fact about this machine, and recording it must not need a commit.
- **A commit that changes no build input is not a stale build.** Upkeep may start git, so it works out whether the checkout's commit differs from the installed one in anything that is compiled, and records the answer. The session-start check reads that record and stays silent for a documentation commit. Without a record it reports as before, so a missing answer makes noise, never silence.
- **Only failure is surfaced, and only a real one.** A suite that failed, or a pair left unverified for more than an hour, is a session-start notice (ADR 0016). A pass, and the minutes a run takes, are silent. Since that notice stays in every session for six hours, a failure is recorded only after two failed attempts: a suite that fails is run once more a minute later in the same clone, and a pass then is recorded as a pass. A run stopped by the time limit is not run again, nor is one that ran more than five minutes before it failed: a run takes one or two minutes, so a long failure is no passing glitch, and a retry could push the result past the hour's grace. A pass on the second attempt is silent too, but leaves evidence, as it may be a fault that comes and goes in a pair that is not run again: the record keeps the first attempt's summary beside the pass and names a copy of that run's log, which only the next pass on a second attempt replaces. Within the suite, the one case judged by the model's reply (that it quotes the health notice) asks up to three sessions; what the hook did is checked in each.
- **The job watches folders, not files.** It fires when `~/.local/bin` changes, which covers a Claude Code update and every Babylon install or rollback, since both replace a symlink there; and when the checkout's `HEAD` log grows. Verified on macOS 27 with Claude Code 2.1.353: launchd fires when a symlink in a watched folder is replaced, and a headless `claude -p` started by a launchd job in the owner's login session signs in.
- **The job file holds absolute paths.** launchd expands no `~`. The file is generated for this home and this checkout, like the install record, and `just install` writes it again on a new machine. `doctor` reports a job file that does not match.
- **Tests never reach the real launchd.** `babylon install` into a scratch home writes the job file there and starts nothing. Only the owner's activation (`just install`) loads the job.
- **Cost.** One suite run is eleven short sessions on the cheapest model, about a third of a cent, per Claude Code update and per install. A failed pair is retried no more often than every six hours unless an agent asks.
- **macOS only**, like the rest of Babylon (ADR 0017).
