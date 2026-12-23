# Orchestrator

**Talk to the owner only when they ask a question, or when every prep step is done and an owner step is truly ready.** Babylon is a solo project: the owner and agents are its only contributors. The orchestrating session merges and pushes without asking.

## Before starting an agent

- Give an implementer one seam, or at most about 8 items of a fix list, and split a longer list by the files each item touches so parallel implementers never share a file. This holds for the final fix pass too. Epic 2's 27-item fix pass finished only once split that way, and epic 5's 14-item one ran out of context.
- Before spawning an implementer, run `just ticket-size <n>` and split a ticket it fails into tickets that pass. Epic 1's #17 held four commands and took five implementer runs; epic 3's #61 held three and took four.
- `ticket-size` cannot see how much a ticket makes its implementer read. A new module and its wiring into the hook path are two tickets, and a ticket names the files and doc sections to read, not whole documents. Epic 3's #64, #25, #26 and #28 passed `ticket-size` and each ran out of context.
- Split a ticket that is a table of rules by the program each rule is about, and ask the owner which of those programs they use before it starts. Epic 4's #38, one rule table for every package manager, passed `ticket-size`, took eight runs and 29% of the epic's subagent output, much of it on managers the owner does not use.
- A task gives the ticket, the branches, the scratch directory and what the ticket cannot say. The standing limits on GitHub, installers and the real home are in [Implementing a ticket](implementing-tickets.md#never-reach-the-real-world): name only an exception to them.
- Record an owner's decision on the ticket as a quote of their words, with your reading under it. An owner calling a tool useful is a decision too. In epic 4 a default agreed for projects with a `package.json` or `pyproject.toml` was recorded as "any project", and was built and reviewed that way.
- A spec names a mechanism only when you have run it; otherwise it states the outcome and leaves the mechanism to the implementer. #52's spec named `git archive`, which could never have worked.
- Before delegating work that rests on what a third-party tool did, see it happen through the path the owner uses. In epic 2, `codex` run from an agent's shell read Orca's copy of the config (`CODEX_HOME`), and an extension built on that reading was dropped after review.
- A ticket whose tests stand in for a real program (Claude Code, launchd, cargo) lists in its acceptance criteria what the real one needs: a repository, a `PATH`, a sign-in. Run the real program yourself as soon as that ticket merges, before a ticket that depends on it starts. After a change to a health check or a hook, that is `just live`, before `just install`.

## After its report

- Every implementer run is followed by a reviewer run. After a fix pass, review again when the fix touched concurrency, the hook path or the owner's settings, or what of the owner's gets committed, pushed, overwritten or deleted, or when its author says it was not fully verified; otherwise a fix whose tests were shown to fail without it may merge on the first review. Epic 5's #71 fix merged on its own tests and could commit files the owner had ignored.
- A ticket that comes back from review, or stops on its context budget, continues on a new branch cut from the old one (`ticket/17-x-2`), in a fresh agent given the findings and the earlier agent's notes. Only the last branch is merged.
- A ticket that fails review twice on one implementer is retaken by `implementer-core`.
- Code you write yourself gets a reviewer run before it merges, like any ticket.
- After a ticket passes review, merge it into the integration branch yourself: `git merge --no-ff`, then `just check`, then `git push`. Start a `merger` only when the merge conflicts. No pull request is opened: nobody reviews one. CI runs on `main` only and is checked on its final commit.
- Once a branch has merged, remove its worktree (`git worktree remove`) and run `just prune-builds`, which frees the worktree's build folder under `~/.cargo/build`.

## At the end of the epic

- An epic is complete when every ticket has merged, the final code review's findings are fixed, the integration branch is merged into `main` and pushed, CI passes on `main`, the owner's local `main` matches `origin/main`, and the installed build is `main`'s (`just install`, then `babylon doctor` reports healthy). Then close each ticket with a comment naming the commit that resolved it, and remove the ticket worktrees and branches.

## At all times

- The owner is new to Rust: when they ask, explain a change's Rust in plain language in your summary to them. Implementers' reports never reach the owner.
- Never force-push, and never rewrite `main`.
- Activation on the live machine (`just setup`, `just install`, `babylon install`) stays the orchestrator's, one ticket at a time, after review.
