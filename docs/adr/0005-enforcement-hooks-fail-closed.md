---
status: accepted, amended by ADR 0021
---
# Enforcement hooks fail closed; lifecycle hooks fail open

Babylon's `PreToolUse` hooks that enforce repository instructions or command policy set `onFailure: "block"` on Claude, and cover every supported tool including `Read`, `Grep` and `Glob`. The goal is instruction-aware repository work, including investigation and planning, not only preventing uninformed writes; fail-open reads would weaken the lazy-loading guarantee. Lifecycle hooks (`SessionStart`, `UserPromptSubmit`, `PreCompact`, `PostCompact`, `SubagentStart`, `Stop`, `PostToolBatch`) and the statusline stay fail-open: a broken Babylon must not stop prompts, and the statusline stays independently operational.

## Verified on Claude 2.1.332

With `onFailure: "block"` a `PreToolUse` hook blocks the call on a crash, a timeout, a missing executable and schema-invalid JSON; the model sees the reason. `SessionStart` with block does not block anything, and `UserPromptSubmit` with block blocks the whole prompt, which is why block is never set there.

**Known gap.** Malformed JSON printed with exit 0 (for example `{bad`) is treated as plain text and the operation runs, even with block set. Babylon does not claim native fail-closed covers it. It is a provider-compatibility regression test.

## Rules

- **Timeouts.** Enforcement hooks carry an explicit timeout, provisionally 3 to 5 seconds, because the default is 600 seconds and a hung hook stalls the session. The ordinary-hook target stays p95 at or under 10 ms.
- **Protocol integrity.** Output uses typed serialization. The complete response is serialized before anything is written. Stdout carries protocol output only, diagnostics go to stderr, and a serialization or output failure exits non-zero.
- **No bypass.** There is no bypass switch or file. A failing enforcement hook also blocks the agent's own repair commands, so recovery is from an external terminal, which is already required whenever Bash is blocked. The binary is installed by atomic replacement so it is never briefly missing; installation is idempotent; `babylon doctor` diagnoses.
- **Marker stays.** Fail-closed cannot protect against a hook that is absent or disabled, so the design of ADR 0004, which is not built, keeps its participation marker.
- **Not a security boundary.** Hooks are reliability mechanisms. They are not a defence against adversarial agents or disabled native integration. Native permissions and repository governance are preserved.

## Compaction recovery

The resolver, not a new subsystem, keeps a per-agent compaction-pending state.

- `PreCompact` persists pending state. The first of `PostCompact` and `SessionStart(compact)` to arrive completes the epoch advance; the other is a no-op, so one compaction advances the epoch once.
- Pending state and epoch transitions are atomic and safe under concurrent hooks, and isolated per agent.
- A gated operation that finds compaction still pending conservatively ends the previous epoch.
- An aborted compaction or uncertain state prefers unnecessary re-delivery over trusting stale delivery state.
- Restoration remains deferred (ADR 0003); recovery never loads chains eagerly.
- Failed, duplicated, interrupted and reordered lifecycle events are specification acceptance tests.

**Residual limitation.** If `PreCompact` fails before persisting pending state and every later compaction hook also fails, Babylon does not learn that compaction happened. No transcript scanning, background polling or other infrastructure is added to close this exceptional case.

## Scope

Claude is the primary implementation target. Shared interfaces stay agent-agnostic, and Codex's unresolved capabilities (ADR 0002) do not block Claude work.

## Amended by ADR 0021

The scope line above is replaced: the foundation's hooks are built for Claude Code and Codex. Codex takes the same `"onFailure": "block"` on an entry, and with it blocks a crash, a timeout, a missing executable, schema-invalid JSON and also malformed JSON printed with exit status 0 (verified on Codex 0.179.0, `docs/hooks.md`). It runs an entry only once the owner has trusted it, which fail-closed cannot cover; health reports it.

## As built: compaction

The compaction-pending state is not built (#32, closed as not needed). No entry is registered on `PreCompact` or `PostCompact`: the session start that follows a compaction ends the epoch (ADR 0003). If that hook fails, Babylon does not learn of the compaction.
