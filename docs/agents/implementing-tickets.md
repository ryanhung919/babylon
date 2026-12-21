# Implementing a Babylon ticket

The procedure every implementer agent follows. The orchestrating session picks the agent. See [Babylon agent roles](roles.md).

## Before writing code

1. Read the ticket: `gh issue view <n> --json number,title,body,comments`.
2. Read its parent epic, which holds the spec: the sections that bear on the ticket, plus Testing Decisions and Out of Scope.
3. Read `GLOSSARY.md` and the ADRs the spec names. Use glossary terms in code, tests and messages.
4. Confirm your worktree is based on the integration branch the orchestrator named, and reset onto it if not. Check the ticket's blockers are merged there. If not, stop and report.
5. Index your worktree with `codegraph init .` (about a second). Find code with `codegraph explore "<symbol names or a question>"`: it returns the relevant symbols' source, line-numbered, and what calls them. Read a file range only for what that leaves out.
6. Look up current documentation with the `ctx7` CLI for any crate, Cargo feature or Claude Code hook behaviour you rely on. Do not write these from memory.

## While working

- Budget your context. Read the ticket, the spec sections that bear on it and the symbols you will change, then start on tests. Epic 1's implementers that read whole files first ran out before writing anything. Commit each working step. If context runs low, stop at a passing commit and report **partly done** with what is left; do not hand the rest to a sub-agent of your own.

- Work test-first with the `mattpocock-skills:tdd` skill. Test at the seam the spec names: the built binary run against a temporary home directory, or the pure render function for the statusline. Write expected results by hand, never derive them from the code under test.
- Build only what the acceptance criteria ask for. A decision the ticket and spec leave open is the orchestrator's: stop and ask, do not guess.
- An acceptance criterion that contradicts an ADR or the spec is a finding. Report it; do not pick a side silently.
- Provider-specific code goes under `crates/babylon/src/provider/<name>/` and is reached through `Provider` (ADR 0021); `just lint` fails on a line outside that folder that names a provider's module, and on a line under `install/`, outside its tests, that names a provider: install and uninstall take each one in a loop over `Provider::ALL`.
- No new dependency without a reason stated in the report. Hook paths have a performance gate (ADR 0017).
- Never touch the real `~/.claude`, `~/.local` or `~/.codex`. Tests use a temporary home directory.
- Keep temporary files in the scratch directory the orchestrator names, in a folder of your own, and stop every process you started before you report.
- Do not run `just install`, `babylon install` or any command that changes the live machine, even where the ticket lists it. The orchestrator runs activation, one ticket at a time.

## Finishing

- Show each new test failing without the code it guards: break that code, name the test that failed, restore it, and say so in the report, one line per test. A test that passes either way checks nothing.
- `just check` must pass. Paste its final lines in the report. A failing or skipped check is reported as such.
- Commit on the branch you were given, with Conventional Commits messages and no AI attribution. Merge the integration branch tip into it before reporting done. Do not push, open a pull request, or close or edit the issue.
- Title a merge commit yourself, `git merge --no-ff -m 'merge: …'`: the commit-msg hook rejects git's default "Merge branch …" title.
- The rule against pushing binds implementers only. See [The orchestrator](#the-orchestrator).
- Report in this shape:
  - **Result:** done, partly done, or blocked.
  - **Branch and commits.**
  - **Acceptance criteria:** each one, met or not, with the test that shows it.
  - **Left for the orchestrator:** activation steps, live tests, open questions.

## The orchestrator

Babylon is a solo project: the owner and agents are its only contributors. The orchestrating session merges and pushes without asking.

- Give an implementer one seam, or at most about 8 items of a fix list, and split a longer list by the files each item touches so parallel implementers never share a file. Epic 2's 27-item fix pass finished only once split that way.
- Before spawning an implementer, run `just ticket-size <n>` and split a ticket it fails into tickets that pass. Epic 1's #17 held four commands and took five implementer runs; epic 3's #61 held three and took four.
- After a ticket passes review, merge it into the integration branch yourself: `git merge --no-ff`, then `just check`, then `git push`. Start a `merger` only when the merge conflicts. No pull request is opened: nobody reviews one. CI runs on `main` only and is checked on its final commit.
- Once a branch has merged, remove its worktree (`git worktree remove`) and run `just prune-builds`, which frees the worktree's build folder under `~/.cargo/build`.
- Code you write yourself gets a reviewer run before it merges, like any ticket.
- A spec names a mechanism only when you have run it; otherwise it states the outcome and leaves the mechanism to the implementer. #52's spec named `git archive`, which could never have worked.
- Before delegating work that rests on what a third-party tool did, see it happen through the path the owner uses. In epic 2, `codex` run from an agent's shell read Orca's copy of the config (`CODEX_HOME`), and an extension built on that reading was dropped after review.
- The owner is new to Rust: when they ask, explain a change's Rust in plain language in your summary to them. Implementers' reports never reach the owner.
- A ticket whose tests stand in for a real program (Claude Code, launchd, cargo) lists in its acceptance criteria what the real one needs: a repository, a `PATH`, a sign-in. Run the real program yourself as soon as that ticket merges, before a ticket that depends on it starts.
- An epic is complete when every ticket has merged, the final code review's findings are fixed, the integration branch is merged into `main` and pushed, CI passes on `main`, the owner's local `main` matches `origin/main`, and the installed build is `main`'s (`just install`, then `babylon doctor` reports healthy). Then close each ticket with a comment naming the commit that resolved it, and remove the ticket worktrees and branches.
- Every implementer run is followed by a reviewer run. After a fix pass, review again when the fix touched concurrency, the hook path or the owner's settings, or when its author says it was not fully verified; otherwise a fix whose tests were shown to fail without it may merge on the first review.
- A ticket that comes back from review, or stops on its context budget, continues on a new branch cut from the old one (`ticket/17-x-2`), in a fresh agent given the findings and the earlier agent's notes. Only the last branch is merged.
- A ticket that fails review twice on one implementer is retaken by `implementer-core`.
- Never force-push, and never rewrite `main`.
- Activation on the live machine (`just setup`, `just install`, `babylon install`) stays the orchestrator's, one ticket at a time, after review.
