---
status: accepted, amended by ADR 0022
---
# Native-held versions are credited from the discovery dialect, not from provider reports

Babylon enforces nested instructions inside the session's starting repository as well as in other repositories, for supported Read, Write, Edit and shell operations. To avoid re-sending what the provider already loaded, it credits a **native-held version** from the discovery dialect: at session start, whatever the dialect says the provider loads for the session's working directory; after compaction, only the set verified as reloaded. Provider load reports (`InstructionsLoaded` on Claude) are not used at runtime. They arrive after Babylon's own `PreToolUse` decision, so they cannot prevent the duplicate they would be crediting, and they are silent for `AGENTS.md` read through the Project instructions setting, which would leave a session started in an `AGENTS.md`-only repository refused once for a chain it already holds.

## Considered options

- **Credit from provider reports.** Evidence rather than prediction, but late, incomplete, and it needed modification-time, batch-joining and attribution rules. Rejected.
- **Credit nothing.** Simplest, but every session re-delivers its own root chain and refuses its first file write. Rejected.

## Rules

- **Session start.** The versions the dialect lists for the session's working directory (the hierarchy from that directory upward, their imports, unscoped rules) are native-held at their content hash when the epoch starts.
- **Compaction.** Only the root set is native-held in the new epoch: the root `CLAUDE.md`, its imports and unscoped rules. Nested files and path-scoped rules are not, and return through the gate.
- **Lazy native loads are not credited.** When the provider loads a nested file or path-scoped rule on a read, Babylon has already emitted it. One duplicate of that file per epoch is accepted.
- **Subagents are credited nothing.** Whether a subagent natively holds the root chain is unverified, so its first touch delivers it.
- **Changes.** A file edited after the epoch started has a new hash, so it is delivered as a new version with a supersession notice (ADR 0006). No modification-time comparison is needed.
- **Known limitation.** A session launched in a way that suppresses native instruction loading is credited falsely for its starting repository's root chain. Babylon cannot see launch flags from a hook.

## Verified on Claude 2.1.332

These observations fix the rules above and seed the regression fixtures.

- After a compaction the root `CLAUDE.md`, its imports and unscoped rules were reloaded. Nested files and path-scoped rules were not.
- `AGENTS.md` read directly through the Project instructions setting produces no `InstructionsLoaded` event, at startup or lazily. Imports of `AGENTS.md` and a symlinked `CLAUDE.md` do.
- Lazy `InstructionsLoaded` events arrived a few tens of milliseconds after the agent's `PostToolBatch`.
- No startup `InstructionsLoaded` event was observed for a subagent.
- Whether a clear reloads the same set as a fresh start is unverified; until a fixture proves it, a clear credits nothing.

## Discovery dialects

Each provider has a small discovery function from a target to an ordered list of instruction versions. It follows the effective provider configuration, not only defaults:

- **Claude:** `CLAUDE.md`, `.claude/CLAUDE.md`, `CLAUDE.local.md`, `.claude/AGENTS.md` and `AGENTS.md` per the Project instructions setting (default: `AGENTS.md` only when no `CLAUDE.md`, `.claude/CLAUDE.md` or `CLAUDE.local.md` exists in the working directory or above), native `@imports`, unscoped and `paths:` rules, and `claudeMdExcludes` from every settings layer. The setting is read from user and managed settings; a `--settings` file is invisible to a hook, which is a known limitation.
- **Excluded or restricted by the provider stays excluded.** Babylon does not bypass `claudeMdExcludes`, `managed-only`, or external-import approval boundaries. Imports it cannot resolve within permitted bounds are named in the chain header as not delivered.
- **Target hierarchy, not session directory.** The dialect is evaluated as if the agent had been started in the target repository, walking up from the target. Babylon's own `CLAUDE.md` therefore never suppresses another repository's `AGENTS.md` in a cross-repository operation. The session's actual starting directory affects only which versions are native-held.
- **User and managed scope** (`~/.claude/CLAUDE.md`, user rules, managed policy) is not repository instruction and is never part of a Babylon chain.
- **Other providers** would supply their own function behind the same interface (ADR 0011). None is built.

## Repository conventions

Existing files are not converted. Babylon and Dragunov use `AGENTS.md` with a `CLAUDE.md` that imports it. Grimoire and Nodal have `AGENTS.md` only. Argus uses a real `CLAUDE.md`, a symlinked `AGENTS.md` and `.claude/CLAUDE.md`. Base carries a 59 KB vendor `AGENTS.md` under `.agents/`, which Claude never reads, so the Claude dialect excludes it.

## Regression fixtures

Provider-specific fixtures cover startup discovery, nested files, imports, path-scoped rules, precedence, configuration variations, subagents, symlinks, worktrees, compaction and instruction changes. `InstructionsLoaded` is used only here, as a cross-check: fixtures compare Babylon's computed chain to provider reports where the provider reports.

## Amended by ADR 0022

A discovery dialect is a description, read by one discovery engine in the core. It is not a function per provider, and "None is built" for other providers no longer holds: Codex has a description.

Under it, Codex takes, in each directory from the nearest root marker (default `.git`) down to the target, the first present of `AGENTS.override.md`, `AGENTS.md` and its fallback names. It has no imports, rules or exclusions. A project with `trust_level = "untrusted"` has no chain. Codex's 32 KiB budget decides only what is native-held: a file Codex cuts or skips is not held whole, and Babylon still delivers it. After compaction Codex re-sends the chain it held when the epoch began. As on Claude Code, a subagent and a clear are credited nothing until a fixture proves otherwise.

## As built

- **Compaction.** What a provider reloads or re-sends after a compaction is declared and not credited, so it is delivered once more (ADR 0003).
- **Changes.** A changed file is delivered as a new version, and the text says it replaces the earlier one. There is no supersession notice (ADR 0006).
- **Undelivered imports** are named in the delivered text. There is no chain header.
