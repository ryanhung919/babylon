# Implementing a Babylon ticket

The procedure every implementer agent follows. The orchestrating session picks the agent. See [Babylon agent roles](roles.md).

## Before writing code

1. Read the ticket: `gh issue view <n> --json number,title,body,comments`.
2. Read its parent epic, which holds the spec: the sections that bear on the ticket, plus Testing Decisions and Out of Scope.
3. Read `GLOSSARY.md` and the ADRs the spec names. Use glossary terms in code, tests and messages.
4. Confirm your worktree is based on the integration branch the orchestrator named, and reset onto it if not. Check the ticket's blockers are merged there. If not, stop and report.
5. Look up current documentation with the `ctx7` CLI for any crate, Cargo feature or Claude Code hook behaviour you rely on. Do not write these from memory.

## While working

- Budget your context. Read the ticket, the spec sections that bear on it and the symbols you will change, then start on tests. Epic 1's implementers that read whole files first ran out before writing anything. Commit each working step. If context runs low, stop at a passing commit and report **partly done** with what is left; do not hand the rest to a sub-agent of your own.

- Work test-first with the `mattpocock-skills:tdd` skill. Test at the seam the spec names: the built binary run against a temporary home directory, or the pure render function for the statusline. Write expected results by hand, never derive them from the code under test.
- Build only what the acceptance criteria ask for. A decision the ticket and spec leave open is the orchestrator's: stop and ask, do not guess.
- An acceptance criterion that contradicts an ADR or the spec is a finding. Report it; do not pick a side silently.
- Provider-specific code goes under `crates/babylon/src/provider/<name>/` and is reached through `Provider` (ADR 0021); `just lint` fails on a line outside that folder that names a provider's module, and on a line under `install/`, outside its tests, that names a provider: install and uninstall take each one in a loop over `Provider::ALL`.
- No new dependency without a reason stated in the report. Hook paths have a performance gate (ADR 0017).
- Keep temporary files in the scratch directory the orchestrator names, in a folder of your own, and stop every process you started before you report.
- Hold overlapping runs at a known point in a test, with a stand-in program that waits. Never rely on timing.

## Never reach the real world

These bind tests and probes by hand, a reviewer's too. A task names only its exceptions.

- **Home:** a temporary home directory. Never the real `~/.claude`, `~/.local` or `~/.codex`.
- **GitHub:** a stand-in `gh`, and a local bare repository where a push has to work. The real `gh` runs only for `--version`, `--help` and reading issues.
- **Tools:** the `init` tests' `Machine` runs the real `uv`, `fnm`, `pnpm` and `cargo` in that home, with their downloads in the build folder. What would install a tool on the machine (`curl`, `brew`, `sudo`) is a stand-in.
- **The live machine:** never `just install`, `babylon install` or any command that changes it, even where the ticket lists it. The orchestrator runs activation, one ticket at a time.

## A ticket that changes the owner's work

When the ticket writes, commits, pushes or deletes the owner's files, or acts on their Git history or GitHub, list every state it can meet before writing code, and what happens in each: a run killed between any two steps, two runs at once, a rerun, and files the owner has ignored, staged, committed or changed between runs. Give each state a test, or the reason it needs none, and put the list in the report. Epic 5's #42 and #43 failed two reviews each on states nobody had listed, and passed once they were.

## Finishing

- Show each new test failing without the code it guards: break that code, name the test that failed, restore it, and say so in the report, one line per test. A test that passes either way checks nothing.
- `just check` must pass on your final commit, with nothing left uncommitted: the reviewer relies on that pass. Run it in the background: it waits while another worktree's check runs, longer than a foreground command may take. Paste its final lines in the report. A failing or skipped check is reported as such.
- Commit on the branch you were given, with Conventional Commits messages and no AI attribution. Merge the integration branch tip into it before reporting done. Do not push, open a pull request, or close or edit the issue.
- Title a merge commit yourself, `git merge --no-ff -m 'merge: …'`: the commit-msg hook rejects git's default "Merge branch …" title.
- The rule against pushing binds implementers only. See the [orchestrator](orchestrator.md)
- Report in this shape:
  - **Result:** done, partly done, or blocked.
  - **Branch and commits.**
  - **Acceptance criteria:** each one, met or not, with the test that shows it.
  - **States covered:** for a ticket that changes the owner's work, the list and each one's test.
  - **Left for the orchestrator:** activation steps, live tests, open questions.
