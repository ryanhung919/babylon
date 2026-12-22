---
status: accepted
---
# Restore instruction chains lazily after compaction, never eagerly

When an agent compacts, Babylon ends that agent's context epoch and re-delivers nothing. Each repository's chain returns at its next first touch or on explicit acquisition, through the same gate and delivery state as the first delivery; an unchanged hash does not skip re-delivery after an epoch change. The only eager output is one epoch notice naming the repositories whose chains were dropped and directing the agent to reacquire before repository-specific decisions. Eager restoration of "active" repositories would spend about 900 tokens per repository on every compaction, even when the next step is unrelated, and "active" needs its own threshold; it is not offered as a configurable mode unless measurement shows a concrete need.

## Considered options

- **Eagerly restore recently touched repositories.** Closes the reasoning gap but pays tokens unconditionally. Rejected.
- **Do nothing after compaction.** Leaves the model believing it still holds rules it lost. Rejected.

## Consequences

- Compaction recovery lives entirely in the resolver; no separate recovery subsystem exists.
- A compaction (`SessionStart` source `compact`) emits the epoch notice. A clear emits none and also discards the agent's repository associations. Whether Codex reports a distinct clear source is unverified.
- A failed or reordered compaction hook is covered by the compaction-pending state in ADR 0005.
- Epochs are per agent. A parent's compaction leaves subagent state untouched.
- On every later access the resolver revalidates instruction hashes, worktree identity and applicable scope. Concurrent first touches by one agent must produce one delivery: the first claims the chain, siblings follow ADR 0002.
- The chain excludes files the provider natively restores in the current epoch (for example the project-root `CLAUDE.md` on Claude); which files those are is set in the per-agent discovery table, not by agent-specific branching in the resolver.
- Remaining limitation: gating enforces delivery only for supported tool operations. It cannot make prose-only reasoning instruction-aware, because no tool call occurs, and it cannot guarantee the model complies. The epoch notice and acquisition reduce the gap; they do not close it.

## As built

A compaction of the main agent ends its epoch at the session start that follows it, and each chain returns at its next first touch. The rest is not built (#32, closed as not needed):

- There is no epoch notice. An agent learns what it lost at its next touch, not before.
- What the provider reloads itself after a compaction is not credited, so it is delivered once more.
- A subagent that compacts gets no session start, so its epoch does not end: it keeps credit for chains its compaction may have dropped.
